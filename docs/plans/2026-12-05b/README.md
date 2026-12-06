# Fix plan, 2026-12-05b (build 21)

Owner, after build 20's live session (host: the owner, guest: a friend on another PC, new characters, about
23 minutes; the guest's game ended after 12 min 48 s with the Alt+F4 below, exit code 0x1):

- "The guest spawned in about 15-20 seconds in after the grafted scion cutscene, but they should spawn in with me
  instead right away.."
- "The guest didn't get the prompt to open doors."
- "The guest experienced a death in the grafted scion fight, and after a short delay they spectated the player.
  Instead, right as the player animation finishes dying, they should spectate the other player instead of the
  short delay."
- "The white fog wall is fixed, it does not appear anymore and we can play further."
- "We made it all the way to the Site of grace where you get Torrent, the guest sat at the grace and did not start
  the cutscene for it. When the host sat down, the guest was pulled into the cutscene, it played the cutscene
  properly and it followed when the host skipped. Right as the cutscene ended, the guest experienced a black
  screen, and the host saw the prompt for the guest losing connection. The guest was stuck in a blackscreen until
  they eventually used alt f4."

Where this plan came from: the build 20 logs of both games (the host's own log, the guest's full log uploaded by
its launcher, the guest's live-forwarded copy), two investigators per problem, a judge who re-checked their
evidence in the logs, the code and (read-only) the game executable, and a sweep of both logs for everything else.
Nothing in these specs has been built or run in the game.

Logs: host `run/unseamless-coop/logs/unseamless_coop-1796531112-5996.log` (H below), guest
`dist/session-logs/2026-12-06-04-48-30_Partner_<id>/logs/unseamless_coop-1796531741-7432.log` (G).
The guest's clock reads about 5.6-5.8 s ahead of the host's; the specs give each line in its own PC's clock.

Status (2026-12-05): 01 (black screen) is built, reviewed by three reviewers and fixed after their findings. 02
(door prompts) is built (PORT item 102, switch `guest_objacts` at index 117, stamp `[defaults 2026-12-05f]`),
reviewed, and fixed after the five review findings (see its "Implementation notes"); NOT run in a game. 03 (scripted
loss return) is built (PORT item 103, switch `scripted_loss_ends_fight` at index 118, stamp `[defaults 2026-12-05g]`),
reviewed, and fixed after its one review finding (the map path's cutscene wait no longer needs `fight_needs_boss_here`;
see its "Implementation notes"); NOT run in a game. 04 (spectating at the death animation's end) is built (PORT item
104, switch `spectate_at_death_end` at index 119, stamp `[defaults 2026-12-05h]`), reviewed, and fixed after two of
its three review findings (the camera line on an early release; the camera reads checked once per load; see its
"Implementation notes"); NOT run in a game. 05 (Melina probes) is built (PORT item 105, switch `melina_watch` at index
120, stamp `[defaults 2026-12-05i]`; log only; see its "Implementation notes"), reviewed, and fixed after its seven
review findings, its static questions (b) and (c) answered (see its "Review fixes"); NOT run in a game. 06 (small
defects) is built (PORT item 106, switches `talk_once` at index 121 and `forward_priority` at 122, stamp `[defaults
2026-12-05j]`; see its "Implementation notes"), reviewed, and fixed after its four review findings (the warp line's
caller in the go-home hook's trampoline; a second talk script of the same NPC; the slow-frame wording recorded; see its
"Review fixes"); NOT run in a game.
The test 7 sheet is docs/SEAMLESS-TEST-7.md. An independent review of the whole build (five lenses, each finding
checked by a refuting reviewer) confirmed two defects, both fixed: the end-wait release limit now counts single
cutscenes, not busy stretches (chained cutscenes each keep their bound; test chained_cutscenes_each_get_their_own_
end_wait_bound), and a deferred world reset is dropped when rest_resets is switched off. All gates passed after the
fixes. Published as build 21 (2026-12-06, DLL a9f3f862, run\ verified, friend update check passed); not yet run in
a game. Next: the run in docs/SEAMLESS-TEST-7.md.

## What the session showed

### 1. The black screen after Melina's cutscene, and the lost connection (most serious)

What happened (logs; sure):
- The host sat at the Gatefront grace, its world reset, and Melina's scene started on the host and, through the
  game's own cutscene message, on the guest. The guest followed the host's skip.
- On the host the scene ended normally. On the guest the game's cutscene manager stopped in its end wait (state
  0x401) and never left it. That end wait waits for the world to be ready (player, area, the end-of-scene time
  and lighting change).
- While stuck, the guest's game stopped reading the host's messages. The host was sending at full rate again, and
  after about 4.5 s the guest's network library closed the connection to the host because its receive buffer
  pool for that connection was empty (a unique reason code; static). It was not Steam: the link was healthy.
- The host saw "lost connection". The guest's game then tried to go home, but its map exit waits for the cutscene
  to be over, so it waited forever: a black screen until Alt+F4.

Why the guest's end wait never passed (medium confidence, not proven): the one thing that happened only on the
guest was that the mod ran the game's world reset 1.7 s INTO the scene (the guest following the host's rest
reset, which on the host ran just before the scene). The reset starts a rebuild of the world's character and
geometry managers, which are exactly what the end wait checks. No other cutscene in the run had a reset inside
it, and all of them ended. Run 33's Melina black screen also came after a host rest reset. Which input of the end
wait stayed false was not logged; the build adds the line that says it.

Two causes the investigators proposed are ruled out: the 15 s lighting blend (the host had the same one and passed
in one frame) and the guest's refused clock set (a refused set leaves nothing to wait for).

### 2. No "Open" prompt for the guest (high confidence)

The cause is found. At the join, the game's own common event 710 sets event flag 201 ("in another player's
world") on the guest. In the game's data, the door rows of ActionButtonParam (and 33 other interactables, 39 rows
in all) carry 201 as their "invalid" flag, and the game's prompt gate draws no prompt while that flag is on. This is
the base game's "only the world owner opens doors" rule, made through a data flag, which is why the earlier
code study found no multiplayer check in the door code. The door probes of build 20 did their job: the finder
chose the right door every time; the refusal is one step later.

### 3. The guest came back 15-20 s after the Grafted Scion cutscene (high confidence)

Build 20 worked as designed (plan 01 of 2026-12-05): the guest came back by itself, without anyone resting. The
time was 19.45 s from the host's cutscene end to the guest's load end:
- 15 s: the host's "boss fight" mark stays on for 15 s after a fight cutscene ends (a cushion for real boss
  phase changes), and both of the guest's release paths wait for it to drop;
- about 0.6 s waiting for the host's next once-a-second place message;
- 3.8 s: the guest's own respawn load (no revive in place exists; this part stays).

A second hazard was found: the Scion's scripted loss plays two chained cutscenes with a 40-70 ms gap between
them. If the fight mark dropped early, the guest's release could fire inside that gap and the guest would lose the
second cutscene. The fix handles both.

### 4. The "short delay" before spectating (high confidence)

It is our own fixed 4 s timer. The game already waits for the death animation before it starts the death sequence
(its YOU DIED moment); the mod then waited 4 s more. Across five held deaths, our part was always 4.00-4.02 s.

### 5. Melina's scene did not start when the guest sat (high confidence on the cause; no fix yet)

Melina's first meeting is the game's common event 950. One of its start tests is "is this my world", which is 0 on
a guest, so a guest's own rest can never start it. The guest's rest did reset the host's world, but the host's copy
of the event checks the host's own player and the host's own "resting" flag, so it ended without doing anything.
Only the host's own rest started it, and the guest was pulled in. Also found: two flags of the scene (951, 953)
were held back from the guest by the mod's "settling after a reset" window, and Melina's conversation flags were
copied to the guest where they do not belong. Who answers Melina's offer, and how the whistle is given on
acceptance, are not known yet (the run lost the guest before the host accepted). A safe fix needs those answers.

### 6. The white walls are gone (live, confirmed)

The owner saw no wall, and both logs show the asset manager stayed in single-player mode with two players, while
the Stranded Graveyard's two multiplayer-only assets were loaded. Build 20's spec 03 works.

### 7. Smaller things (the sweep)

- The rune log's 2000-line budget was used up in the first minutes by "+0" lines, so later rune causes were never
  logged.
- Each followed reset leaves 96-126 temporary map flags untouched (over the limit of 56). Unknown whether any is
  enemy or object state.
- The host had two long frames (1.1 s, 0.5 s) at the moment the guest connected.
- A talk line was played twice on each game (17 ms and 100 ms apart).
- Nothing logged the guest's stuck trip home for 150 s.
- The forwarded guest log is mostly probe noise, without the guest's time.
- Several misleading log texts.
- Privacy: clean on both games. Network timing: as specified.

## What gets built

Build order: 01, 02, 03, 04, 05 (probes only), 06. 03 and 04 both edit `boss_rules::early_frame`: build them one
after the other in that order and keep the release checks ahead of the spectate step.

### 01. The guest's cutscene always ends ([spec](01-cutscene-end-black-screen.md))

- No world reset runs inside a cutscene, a load or a map exit, on either game. A reset that comes in then waits
  until the scene has been over for 1 s, and is dropped if a load ran meanwhile (the load already reset the world).
- The guest's cutscene end wait is bounded: when it waits only on the end-of-scene time and lighting (which the
  host owns), it is closed 1 s after the host's scene ended (at most 3 s). An end wait on the area itself waits up
  to 20 s. Out of a session, or once the game's trip home has started, it is closed after 2-3 s.
- The black-screen rescue also works out of a session (where the game is going home).
- Probes: every input of the end wait, the receive pool of the host connection, the trip home's states.
- Switches: `reset_after_cutscene`, `epilog_bound`, `fade_rescue_alone` (behaviour), `epilog_watch`,
  `recv_pool_watch` (probes).

### 02. Door and lever prompts for the guest ([spec](02-guest-door-prompts.md))

- On the guest's game only, in memory only: the 39 action-button rows that the game hides "in another player's
  world" (flag 201) are opened. They go back to the game's own values when the session ends, the role changes or
  the switch goes off. The flag itself, and the event that sets it, stay as they are.
- The door finder's line now says whether a prompt was registered, shown and pressed.
- Switch: `guest_objacts`.

### 03. The guest back about 5 s after the Scion cutscene ([spec](03-scripted-loss-return.md))

- The host's fight mark drops at once when the host stands outside the area of a scripted loss's boss (the Chapel
  of Anticipation only), instead of 15 s after the cutscene.
- A held guest's quiet release waits until its own cutscene has been over for 1 s (the chained-cutscene gap).
- Expected: the guest stands next to the host about 5 s after the host's cutscene ends.
- Switch: `scripted_loss_ends_fight`.

### 04. Spectating at the end of the death animation ([spec](04-spectate-at-death-end.md))

- A held death spectates the living player at the game's own YOU DIED moment, not 4 s later.
- The log gives 0 HP -> the game's death mark -> spectate timings and the camera's type, so a remaining pause can
  be measured.
- Switch: `spectate_at_death_end`.

### 05. Melina and Torrent: probes only ([spec](05-melina-torrent-probes.md))

- No behaviour change. Log lines that answer the questions the fix needs: how the whistle is given on acceptance
  and which flags acceptance sets, who runs Melina's talk, how a guest's waiting cutscene event matches the host's
  message, event 950's later steps, its verdicts per rest.
- The fix itself (guest sits first; both get Torrent) is described there as a direction, to be specified after the
  next run.
- Switch: `melina_watch` (probe).

### 06. Small defects of the session ([spec](06-session-side-fixes.md))

- The rune log keeps its budget for real rune gains and says when it stops.
- A talk line is never played twice on the listener.
- The forwarded guest log carries the guest's time and puts boss, session, cutscene and door lines first.
- Timing lines for the host's long frames at the guest's connect; the followed reset names the flags it left.
- Misleading log texts fixed.
- Switches: `talk_once`, `forward_priority`.

## Owner decisions (the defaults the specs use)

All defaults are the judges' recommendations.

| choice | default used |
| --- | --- |
| The guest's game closes its own cutscene end early when it waits only on the end-of-scene time/lighting change and the host's scene has ended | yes: 1 s after the host's end, or after 3 s. Cost: a moment of the old sky until the host's time arrives |
| The guest's area is really not ready (end wait on the area) while still in the session | close it after 20 s, with a message; a fall through unloaded ground is then caught by the death/respawn path. The other choice is "never in a session" (wait for the drop) |
| The guest follows a host world reset only after its cutscene ends | yes; enemies come back on the guest one scene later |
| Message when a cutscene end is closed | "The cutscene did not end on this game; it was closed." on the game's own message line |
| Which prompts open for the guest | all 39 rows the game hides "in another player's world" (doors, levers, lifts, other interactables, DLC rows), per "Nothing should be blocked because it's multiplayer" |
| Rows gated by flag 202 (three doors) | left alone and logged: 202 never comes on today; if it did it would block the host too |
| The guest opens a door first | it opens on the host's game too, through the game's own use |
| The guest lacks the item a door needs | the game's own failure message (not multiplayer) |
| What "right away" after the Scion can mean | about 5 s after the host's cutscene ends: the guest's own copy of the cutscene must end first and its load takes about 3.8 s |
| Where the fight mark drops at once | only after a scripted loss (the Chapel, map 0x0A010000); other bosses keep the 15 s cushion, and a probe gathers evidence |
| Wait after this game's own cutscene before a quiet release | 1 s (0.5 s is possible at a small risk of splitting a longer cutscene chain) |
| Send the host's place right after its fight mark drops | yes (saves up to 1 s for every boss; one small message per fight edge) |
| Spectate at the game's death mark instead of 4 s later | yes |
| Falls and kill-volume deaths (the mark comes at about 0 HP) | an immediate cut, as vanilla's YOU DIED banner does |
| A pause still seen after the fix | the game's own part; no change until the timing lines measure it |
| Melina when the guest sits first / sharing Torrent | not in build 21 (probes only). Directions for later: the host is pulled into the scene and only the host skips; the player who sat answers Melina; on acceptance the whistle (only if the other has none), 951/953 and the acceptance flags go to whoever is present; a refusal shares nothing; no catch-up for a Melina met before the join |
| May the guest play Melina's scene alone if the host's play cannot be made safe | no (it would let the guest skip); keep the host-sits-first path until it is safe |
| A disassembler for the Melina static questions | first try dumpbin, which is already on this PC (the black-screen judge used it read-only); ask before installing anything (capstone, or Ghidra with JDK 21) |

## What only the next live run can prove

One session (SEAMLESS-TEST-7, written when build 21 is published), in this order:
- **02**: the guest reaches the Chapel exit first and waits about 5 s with the host away: "Open" on the guest's
  screen; on the guest `press entry ... allowed` and `use here`, on the host `use from the other game applied`.
  Then a lever in the Stranded Graveyard, then a door the host opened (as today).
- **03 and 04**: the guest dies first to the Grafted Scion. The guest's camera cuts to the host where YOU DIED would
  have shown, with no extra wait. After the scripted loss the guest appears next to the host about 5 s after the
  host's cutscene ends (host: `fight off (this player left the scripted loss's map ...)` during cutscene 1; guest:
  no release in the gap between the two cutscenes, a release about 1 s after its cutscene 2 ends).
- **01**: at the Gatefront grace the HOST sits first. Melina's scene plays on both; the host skips. Pass: the guest
  logs `reset deferred (cutscene)` and the reset after the scene, its manager reaches 0x0 within about 1-2 s of the
  host's, no `epilog` release or a PENDING one only, no leave code 0x81040006, the receive pool stays under half.
  If the end wait holds anyway, the probe line names the input.
- **05**: then the host accepts Torrent while the guest is still there; the logs show how the whistle is given and
  which flags acceptance sets. Later, at another grace of event 950 (The First Step is one), the guest sits first:
  nothing new is expected; the verdict lines record why.
- **06**: no talk line twice; the rune lines last the whole session.

## Live switches of this batch

Appended after build 20's last switch (`no_multiplay_walls`, index 111, stamp `[defaults 2026-12-05d]`). The
judges each assumed index 112 for their own switch; the order below is the build order. The implementer takes the
next free index and letter if the tree moved on.

| index | name | spec | kind | default | stamp |
| --- | --- | --- | --- | --- | --- |
| 112 | `reset_after_cutscene` | 01 | behaviour | on | `[defaults 2026-12-05e]` |
| 113 | `epilog_bound` | 01 | behaviour | on | e |
| 114 | `fade_rescue_alone` | 01 | behaviour | on | e |
| 115 | `epilog_watch` | 01 | probe | on | e |
| 116 | `recv_pool_watch` | 01 | probe | on | e |
| 117 | `guest_objacts` | 02 | behaviour | on | `[defaults 2026-12-05f]` |
| 118 | `scripted_loss_ends_fight` | 03 | behaviour | on | `[defaults 2026-12-05g]` |
| 119 | `spectate_at_death_end` | 04 | behaviour | on | `[defaults 2026-12-05h]` |
| 120 | `melina_watch` | 05 | probe | on | `[defaults 2026-12-05i]` |
| 121 | `talk_once` | 06 | behaviour | on | `[defaults 2026-12-05j]` |
| 122 | `forward_priority` | 06 | behaviour | on | j |

The final `LIVE_FILE_STAMP` is `[defaults 2026-12-05j]`; `LIVE_NAMES` and `LIVE_ON` grow from 112 to 123 entries.

PORT items: 101 (01), 102 (02), 103 (03), 104 (04), 105 (05), 106 (06), in docs/PORT-2.7.2.0.md.

## Gates for the whole batch

`cargo test --workspace`, both clippy runs with `-D warnings` (as in build 20), the release build,
`node scripts/port/check-source.cjs "<eldenring.exe>"` exiting 0 with every new `*_PROLOGUE` listed as `matches`,
no Cargo.lock change. Each spec had reviewers before build 20; the same process applies (reviewers, a fixer, an
independent second review) before the owner publishes.
