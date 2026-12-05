# Fix plan, 2026-12-04

Owner: "Write and work on the fix plan for these problems. Look into finishing the items in game to open and
close the connection as the host, and joining and leaving the world as the guest." Later the same day: PlayStation
button icons, chosen in the game's own "Device for On-Screen Prompts" setting.

Where it came from: a full read of the project (30 readers, 2026-12-04) found the problems below. Each was then
researched by one engineer, attacked by a critic, rewritten into a final spec and checked against the code. The
specs are the six numbered files in this folder. Nothing in them has been run in the game yet.

Build order (one after the other, so the changes do not collide): 04, 01, 02, 05, 03, 06.

## What gets built

### 01. Repeatable sessions and the in-game items ([spec](01-session-reopen-and-items.md))

The host's item opens and closes its world; the guest's item joins and leaves. F9 and F10 do the same. Both can
be used as often as wanted without restarting either game (until now one game start allowed exactly one session,
and a second try did nothing, silently).

- Every step is said on the game's own message line and in the item's name. (Mod "toasts" are invisible today
  because the overlay is off on both PCs.)
- When the guest leaves, closes its game or loses the link, the host's world stays open and the guest can walk back
  in. Build 16 instead ended the host's session 3 seconds later, for good.
- Close World or F10 on the host really ends the session and sends the guest home. A closed world stays closed
  until Open World or F9.
- The guest tries a join twice per press, then says so. It no longer retries by itself for two minutes.
- The first open, first join and first leave run exactly the game steps that worked on build 16.
- Switches: `session_repeat`, `host_keeps_session`, `session_flow`.

### 02. World state drifting apart ([spec](02-world-state-drift.md))

- A change the guest's game already shows is still written to the guest's own save (it was thrown away).
- A guest's pickup in the host's world is marked taken in its own save at once. "You already have this item" now
  follows the character's real save, not a side file kept under the character's name.
- One player's key-item and shop markers no longer leak into the other player's save.
- After the host rests, the guest's game drops its stale temporary markers instead of switching them back on in
  the host's world.
- Switches: `held_flags`, `net_flags_home`, `pickup_flags`, `map_flags_only`, `reset_temp_flags`.

### 03. Log privacy ([spec](03-log-privacy.md))

- Every Steam ID in a log becomes a short tag that is the same for one player in both logs, and cannot be turned
  back into the ID without the group's co-op password. Windows user folder names, the Steam display name, the
  password and the log channel link are removed as well.
- Cleaned three times: when the mod writes its log, when a guest's lines reach the host, and in the launcher
  before anything is uploaded.
- The files sent to friends no longer contain the builder's Windows user name.
- A tool makes cleaned copies of the logs already on disk. Nothing old is deleted.
- Switch: `log_privacy`.

### 04. Hook collisions and silent no-ops ([spec](04-hooks-and-patches.md))

- Two of the mod's own hooks sat on the same game function (the one the game runs when a join fails). On the host
  that could freeze the game. They become one checked, log-only hook.
- The game change that never applied on anyone's PC is removed: study showed it could not help with a guest
  present. The publishing check now catches that kind of mistake.
- The smoother-partner change (network thread every 8 ms instead of 33 ms) never switched on. Now it does, only
  once both players stand in the world, and it steps back whenever someone joins, leaves or loads.
- A guest who joined instantly and has no list of map-piece owners asks the host for it.
- Switch: `ask_owners_at_join`.

### 05. Build identity, mismatch warning, licence notice, publishing ([spec](05-build-identity-licence-publish.md))

- Every build names itself exactly (release number, a fingerprint of its sources, a fingerprint of the loaded
  file). Builds 16 and 17 printed the same id.
- When host and guest run different builds, each game says on screen who has to restart the launcher.
- Every friend's folder gets a text file with the licence notices of the open-source parts, the game library's
  first. It arrives through the normal update.
- "Publish build" also puts the owner's own `run\` folder on the published build, checked by fingerprint.
  (On 2026-12-04 build 17 was published while `run\` stayed on build 16.)
- Publishing refuses a friend config that would carry host-only test settings.
- Switch: `build_warning`.

### 06. PlayStation button icons ([spec](06-playstation-button-icons.md))

- "Device for On-Screen Prompts" in the game's own options gets two more entries, "DualShock 4" and "DualSense".
- No artwork is shipped: the PC game files already contain FromSoftware's own PlayStation glyphs, and the mod asks
  the game for them by name. A glyph the installed game does not have keeps its Xbox picture.
- The game's own saved setting stays one of its two normal values, so playing without the mod is unaffected. The
  PlayStation choice is kept in a small file in the mod's folder.
- The controller pictures on the Key Bindings and Controller Settings screens are a second stage. This build only
  carries a read-only check that reports whether the PC menus contain them.
- Switches: `pad_glyphs`, `pad_menu_entries`, `pad_picture_probe`.

## Defaults the specs use (the owner can change any of them)

| Choice | Default used |
|---|---|
| Host after the guest leaves | world stays open, host stays in the session alone |
| A closed world | stays closed until Open World or F9, also after a reload |
| F9 on the host | opens a closed world |
| Guest join retries | two tries per press, then a message |
| Holding a failed join (the old "swallow") | removed |
| Changes in the last 20 s before a session ends | not carried over (short-lived markers would get stuck) |
| Items in an old ledger file but not in the character's save | can be picked up once more |
| Old raw logs on disk and in the log channel | left alone; a cleaning tool is provided |
| Build mismatch | warns on screen, does not block the session |
| Licence notices | every open-source part, about 320 KB of text |
| PlayStation entry names | "DualShock 4", "DualSense" |
| PlayStation Back button | the game's touchpad glyph |
| Order of the prompt-device entries | Game Pad, Keyboard and Mouse, DualShock 4, DualSense |

## What only a live run can prove

Each spec ends with a "One-run proof": what to do in one session and which log lines settle each open point. The
main ones: a second host session and a second guest join in one game start; the items themselves (no log has ever
shown one used); whether the game's message line shows a message while no session is up; whether the options row
accepts four entries; whether the installed game has all 42 PlayStation glyph names.

## Status, 2026-12-05: published as build 18, NOT run in the game

All six specs are implemented. Each was reviewed by three reviewers and fixed; then six more reviewers took a second,
independent look at the finished batch (first join on host and guest, the PlayStation menu hooks twice, the log
scrubber and publish scripts, save flags and integration) and eight of their ten findings were fixed. Each spec's
"Implementation notes" say what differs from its text.

Checks on the final tree (automated, not gameplay): 696 tests pass, both lints clean, release build, the game-address
check with no failures, Cargo.lock unchanged. A scan of the changes found no Steam ID, user name, password or log
channel address.

Publish build, dry run of the new build step only (nothing signed, staged or pushed): the build from the mirrored
cargo home works offline and its files hold no user-profile path (the plain build's mod file holds 139). Signing,
staging `run\`, the push and the friend check had their first real run with build 18.

Build 18 was published on 2026-12-05 through the new publish script: release gate 0 profile strings, `run\` staged and
hash-checked, GitHub served it, and an install from the build 17 friend zip updated itself and passed its start check.

Checklist for the live session: [docs/SEAMLESS-TEST-5.md](../../SEAMLESS-TEST-5.md).

Open, for the owner:

- Temp map flags (thousands digit 2 or 5) are written to the guest's own save like other map flags. Whether they are
  off again at home is not known; a log-only read (`flag_sync: temp flags written home last session, read at home
  after ...`) answers it in the next session. Not read after a rest at home (no signal for it without a new hook).
- A guest on this build in the world of a host still on build 17: after the host rests, temp flags the guest's game
  cleared stay cleared in its copy of that world (no save is touched). The build warning tells the host to restart.
- Three or more players: two joins in one frame keep the 33 ms network period for up to 15 s.
- Closing the console window during a publish (not Ctrl+C) leaves `run\` on the unpublished build; the next publish
  repairs it.
- Stage 2 of the PlayStation icons (controller pictures in Key Bindings and Controller Settings) waits for the probe.
