# Fix plan, 2026-12-05 (build 20)

Owner, after build 19's live session (host: the owner, guest: a friend, new characters): "The guest experienced
death and was spectating me after the grafted scion scripted death. I had to touch a grace to get them spawned back
in. There was also the white fog walls the stranded graveyard. The guest was unable to open the doors, the prompt
never appeared."

Owner, about the walls, later the same day: "there was not a statue next to it, it wasn't one of the stonesword
key fogwalls. It was on both of our screens. It appeared to the fogwall that prevents multiplayer from exploring the
map together."

Where this plan came from: both build 19 logs, compared with build 16's test 3. Two investigators per problem and a
judge who re-checked their evidence. Then a read-only study of the game executable for each problem (boss bars,
the multiplayer walls, the door prompt). Nothing in these specs has been built or run in the game.

Status (2026-12-05, end of day): specs 01, 02, 03 and 05 are BUILT (uncommitted, not published, NOT run in the
game); 04 has no code. Each spec had three reviewers and a fixer, then an independent second review (five lenses,
each finding checked by a skeptic): one finding confirmed (capped log kinds without a cap line) and fixed. All
gates pass on the final tree (workspace tests, both clippy runs with -D warnings, release build, check-source, no
Cargo.lock change). Live switch stamp `[defaults 2026-12-05d]`, 112 switches. Published as build 20 (2026-12-05, DLL 6476a3a5); not yet run. Next:
the run in docs/SEAMLESS-TEST-6.md. Working notes and listings (not for the repo):
re-output/scratchpad-2026-12-05/ (git-ignored).

## What the session showed

### 1. The guest stayed a spectator after the Grafted Scion

What happened (from the logs; sure): the guest really died in the Scion fight. The host did not: the scripted loss
left the host at 1 HP. The mod held the guest's death and let it watch the host, as designed for boss fights. When
the story's cutscene moved the host to the Stranded Graveyard, the mod treated the move as a boss's second phase,
because the host's game still said "in a boss fight". So the guest kept spectating until the host rested at a grace
(102 s). Test 3 failed the same way.

Why the host's game still said "in a boss fight" (static reading of the game; strong, but one step inferred): the
boss health bar keeps the boss's identity until the next load or a boss-cleared step. The HUD never empties it.
The mod counted "a bar slot is not empty" as "in a fight", so the Scion's leftover bar kept the fight on in the
Stranded Graveyard. No log line records the bar, so whether the Chapel's script hid the bar is still unproven.

Also found: the dead guest's own move was sent to the host as if it were alive (the game cleared its "dead" flag
at 0 HP).

### 2. The white walls

They are the game's own co-op boundary walls. The static reading (high confidence on the code): these walls are
assets that the game data marks "multiplayer only". The engine shows them while its asset manager is in multiplay
mode, which each game turns on by itself as soon as it counts two players. That fits everything the owner saw:
both screens, appearing when the guest arrives, no statue, no prompt, and no script answer changing on the host.
The mod never touched this part of the game. Medium confidence that the walls seen are exactly these assets: the
game data rows were not read (the mod must not touch them). One probe line proves it in the next run.

### 3. No "Open" prompt for the guest at doors

The cause is NOT established. What is known:
- In build 19 the guest was never alive in front of a closed door. In the Stranded Graveyard it was dead and
  spectating while the host opened the doors, and it left by a map trip 9 s after coming back.
- The door prompt code in the game reads nothing about multiplayer (static). Two of the judges' five suspects are
  ruled out.
- One real cause was found: while the mod's spectate camera points at the partner, the guest's game looks for doors
  around the partner's character, so the guest's own body gets no prompt. The mod clears this on every release; a
  guard now makes sure it can never stay behind.
- Second finding: when the host opens a door that is not loaded on the guest's game, the game drops that news; the
  guest later gets only the raw "open" flag from the mod. That fits test 3's exit door, but the game's code should
  still show a prompt there, so it does not fully explain it.

So this build adds probes for doors (and fixes nothing at doors yet), with a test choreography where the guest
goes first.

## What gets built

Build order: 01, 02, 03, 05. Nothing is built for 04.

### 01. No spectating after a scripted loss ([spec](01-scripted-death-no-spectate.md))

- A boss fight counts only while the bar's boss is in this player's own area (or for 15 s after a fight cutscene).
- A dead guest whose host is moved inside a fight waits until the host's fight is over, then reappears next to the
  host, quietly (no YOU DIED). About 15 s after the host's cutscene ends.
- A real boss phase change keeps a dead player spectating, as before.
- No quiet respawn starts while this game's own cutscene plays.
- A player at 0 HP is never sent to the others as alive.
- A living player never keeps the spectate camera (it would move door prompts to the partner).
- Switches: `fight_needs_boss_here`, `spectate_camera_guard`.

### 02. Probes for the walls and the doors ([spec](02-wall-and-door-probes.md))

Log only, each behind its own switch (default on), each with caps and no stall risk:
- `wall_watch`: when each game's asset manager enters multiplay mode, and which multiplayer-only assets are loaded.
- `draw_watch`: every wall, effect and door state the game's scripts change, per game.
- `objact_watch`: for every door, lever or chest: found or not, which character was tested, press allowed or
  refused, and whether the other game's door use arrived.
- `door_watch`: repaired, so a door the guest reaches late is still logged.
- `script_watch`: the logging blind spots of build 19 closed (map scripts per map, full start-up scripts, the
  talk-question flood).
- The two logs line up by load number.

### 03. No multiplayer walls in a session ([spec](03-white-walls.md))

- One small change in the game's code, on both games: the asset manager stays in single-player mode in a session,
  so the multiplayer-only walls never appear. The Colosseum keeps its own.
- Nothing sends a guest home for walking past where a wall stood (checked statically: the tether, the distance
  countdown and the go-home path are all already off).
- Switch: `no_multiplay_walls`. Turning it off mid-session brings the walls back within a few seconds.

### 04. The door prompt ([spec](04-door-prompt.md))

- No code. It says which probe line picks which fix, and what that fix would be.

### 05. Small defects of the session ([spec](05-session-side-fixes.md))

- One log line still printed a raw player identity at its source (the log cleaner caught it). Fixed at the source.
- The faster network period now steps back while the other player loads, and at the very start of this game's
  own load (it was 0.7 s late).
- Three misleading log texts fixed (grace repair "level now 0", "coop = off (no co-op password)", the controller
  picture probe).
- The guest's forwarded log did not stop after 27 s, as first thought: it is a sample (at most 8 lines a second)
  that runs to the guest's leave. Both logs now say so.
- Switch: `quick_net_tick` (existing, new text).

## Owner decisions (the defaults the specs use)

| choice | default used |
| --- | --- |
| After the Scion's scripted loss, the dead guest reappears next to the host | about 15-18 s after the host's cutscene ends, no YOU DIED; no message (your rule: the host's script moves are quiet for the guest) |
| The 15 s wait after a fight cutscene | 15 s (20 s is possible at no real risk, but the guest waits 5 s longer) |
| Does the guest's death at the Scion count (death debuff, runes left in the Chapel)? | yes, as today: it was a real death |
| Spectating until someone rests or the boss dies, for ordinary boss deaths | kept (your rule of 2026-12-03) |
| Multiplayer-only walls in a session | none, on both games (your rule: nothing blocked because it's multiplayer) |
| The Colosseum's own multiplayer-only assets | kept (only quick matches use them) |
| The build-17 rule for script-drawn walls on the guest (`guest_world_drawing`) | left as it is (it does not touch these walls; it can be retired later) |
| After a death reload the guest's game treats it as a host-type character (type 0) | left as it is; the probes tag the character type so its effect on doors shows |
| A door the host opened while the guest was far away | open on the guest when the game's own news arrived; when not, closed but openable by hand; never closed with no prompt (built after the probe) |
| The guest opens a door first | it opens on the host's game too (the game's own way) |
| Doors that open "from this side" only for a host | the guest may use them, once the probe shows the case |
| Next test: the guest goes first at each door type while the host waits | yes; without it the run cannot settle the doors |
| Keep the door and wall probes in the friend's build | for the next two sessions, then off by default |
| PlayStation pictures in Controller Settings (stage 2 of the PlayStation icons) | not possible from the game's own pictures: the PC menu has only its Windows picture there. Key Bindings has them. Stage 2 waits for a decision |

## What only the next live run can prove

One session, the steps in 02 ("Test choreography"):
- **01**: the guest dies first to the Scion; the host does NOT rest for 60 s in the Stranded Graveyard. The guest
  should reappear next to the host by itself. The host's log names the boss bar it ignored and when its fight
  ended. If the guest still waits, the new held-state lines name the reason.
- **03**: both walk through the doorway where the white wall stood. No wall on either screen, and the probe line
  stays at "single-player mode" with two players. Optional: switch `no_multiplay_walls` off and on once to see the
  wall come and go.
- **02/04**: the guest goes first to the Chapel exit, to the first Stranded Graveyard door, to a lever, and comes up
  to the Limgrave exit after the host opened it alone. Each attempt gets lines on both games that pick one door
  branch.
- **05**: the host steps back to the slower network period while the guest reloads; no raw identity is caught by the
  log cleaner.
- Unknowns that remain after the run are listed at the end of each spec.

## Live switches of this batch

Appended after the 2026-12-04 batch (its last switch is `pad_picture_probe`, index 103, stamp
`[defaults 2026-12-04i]`). The implementer takes the next free index and letter if the tree moved on.

| index | name | spec | kind | default | stamp |
| --- | --- | --- | --- | --- | --- |
| 104 | `fight_needs_boss_here` | 01 | behaviour | on | `[defaults 2026-12-05a]` |
| 105 | `spectate_camera_guard` | 01 | behaviour | on | a |
| 106 | `draw_watch` | 02 | probe | on | `[defaults 2026-12-05b]` |
| 107 | `objact_watch` | 02 | probe | on | b |
| 108 | `door_watch` | 02 | probe | on | b |
| 109 | `wall_watch` | 02 | probe | on | b |
| 110 | `script_watch` | 02 | probe | on | b |
| 111 | `no_multiplay_walls` | 03 | behaviour | on | `[defaults 2026-12-05c]` |
| (existing) | `quick_net_tick` | 05 | behaviour, new text | on | `[defaults 2026-12-05d]` |

