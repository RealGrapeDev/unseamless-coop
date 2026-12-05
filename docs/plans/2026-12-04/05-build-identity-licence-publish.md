# 05 - Build identity, mismatch warning, licence notice, and publishing that also updates the host

Date: 2026-12-04. Game: ELDEN RING 2.7.2.0. All paths are relative to the repo root.
Nothing in this spec was built or run. Evidence is labelled **live** (a session log), **static**
(read in the code, the scripts or the game image) or **inferred**.

## Goal

- Every build of the mod names itself exactly: its log says which release it is, which sources it
  was built from, and the SHA-256 of the DLL file that is loaded. Two different DLLs can no longer
  print the same id.
- When two players run different builds, both are told on the game's own message line who has to
  restart the launcher, also when the two builds cannot talk to each other at all.
- Every friend's folder carries a `THIRD-PARTY-NOTICES.txt` with the licence texts the shipped
  files must be accompanied by, the game library's two NON-AI texts first of all.
- "Publish build" leaves the host's own `run\` folder on exactly the published build, proven by
  hash, or changes nothing at all.
- A friend's config can never inherit the host's session-creating probes, and a co-op password can
  never reach a public release description.

## What is true today

Build identity
- static: `crates/unseamless-coop/build.rs` `emit_build_id` re-runs only when `build.rs`,
  `.git/HEAD` or `.git/index` change. The id is `git rev-parse --short=7 HEAD` plus `-dirty` from
  an unscoped `git status --porcelain`. A source edit does not re-run it.
- live: the host log and the guest log of 2026-12-04 both read `build_id    = b743c18`,
  `mod_version = 0.12.0`, while `dist/release-17/update.toml` lists a DLL with a different hash
  than the one in `run\`. Same id, different files.
- static: the id is only ever printed (logger header, overlay, diag report). Nothing parses it.
- static: `crates/launcher/src/release.rs` `cmd_pack` takes the label's commit from git at pack
  time, not from the DLL; with `--label` the label carries no build number. It already finds a
  string literal inside a built binary (the release key check on the launcher).
- static: a build script that re-runs makes cargo recompile its crate (inferred from cargo's
  fingerprinting; the first publish output settles it, see "One-run proof").

Mismatch warning
- static: `coop.rs` `update_link_status` compares `PROTOCOL_VERSION` (0.1.0) by major only, and
  only once the side channel is linked. `steam.rs` writes `usc_ver` in `poll_create`; nobody reads
  it. The wire `VERSION` is 8; a frame with another version is dropped by the decoder
  (`unseamless-core/src/protocol.rs`), so two builds with different wire versions never link and
  the driver gives up after `HANDSHAKE_TIMEOUT` (20 s) with a toast.
- static: `notify::toast` and `set_banner` are drawn only by the overlay; both shipped configs set
  `debug.overlay = false`. Players see only what goes through `coop_messages::show`.
- static: `LobbyDiscovery::exchange_game_lobby` runs once a second on the co-op driver thread from
  `run_session`, linked or not. The host arm writes lobby data and reads member data, the guest
  arm does the reverse and ends in two early returns around the `usc_game` read.
  `LOBBY_MAX_MEMBERS` is 2: a host sees at most one partner.
- live: both directions deliver. Guest log 2026-12-04: `usc_dest` and `usc_game` read 1.0 s after
  joining. Host log: `coop: a guest asked to pass the time to 10:30:00 (usc_time)`.
- static: the guest writes `usc_rest` (member data) on its first exchange tick, always
  (`rests_last` starts at `u32::MAX`). Every host writes `usc_ver` at lobby creation.
- static: the host's `run_session` and its `linked` flag outlive the guest's process: the host
  leaves only through `host_alone_check` (after a guest was counted in the game session), the
  leave key, or a new Open/Join.
- static (game image): `coop_messages::show` calls `0x1408122D0(priority, force, &MenuString, 0)`,
  which returns a byte: 0 when the pointer at `0x143D72910` is null, otherwise what
  `0x14076F640` returns, which is what the queue push `0x140845410` returns. That push answers 0
  ("not queued") when: a UI-state test fails (`0x140B3EEE0([0x143D793D0], 2)` is 0 and the byte
  at `+0x5E` of the object at `[[0x143D72840]+8]` is non-zero); the new entry's priority word is
  negative; the queue's ceiling word at `+0x10` is set and lower than the new priority; or the
  queue's head entry has a lower priority number (more important) than the new one. When the head
  has a higher number the queue is emptied first (`0x1408451F0`), then the new entry is pushed:
  a later, more important game message removes ours. The insert the push ends in (`0x1408455A0`)
  answers 1, or 0 when it gets no free entry (one more "not queued"). `show` declares no return
  value and logs `coop_messages: shown: ...` unconditionally. Our priority is `0x63`.
- static: `coop_messages::BASE` is 0 and `ARMED` false until `coop_messages::install` ran;
  `show` tests `ARMED` first, so it never reads a prologue at `0 + offset`.
- live: the longest text logged as shown is 60 ASCII characters (guest, before any game session).
- static: `SessionActionsTick::module_ticks` runs on the game thread each frame, only when
  `solo_rules::modules_installed()` (which is also when `coop_messages` is installed).
  `auto_session` starts sessions only while `playstate::in_gameplay()`.
- static: a host's `LobbyDiscovery::poll` runs every 250 ms in `run_discovery` while it waits for
  a guest (`Role::Hosting`); `run_session`, and with it the once-a-second exchange, starts only
  when a guest is in the lobby.
- static: `docs/plans/2026-12-04/01-session-reopen-and-items.md` (spec 01 of this batch) also
  edits `coop_messages::show`, `run_session` (it takes `&mut LobbyDiscovery`, and a host keeps
  one lobby and one `LobbyDiscovery` across guests), `LobbyDiscovery::start`, the three `LIVE`
  arrays and `LIVE_FILE_STAMP`. Neither spec is implemented; see "Landing next to spec 01".
- static: `enum Live` ends at `GuestWorldDrawing`; `LIVE_NAMES` and `LIVE_ON` have 90 entries;
  `LIVE_FILE_STAMP` is `"[defaults 2026-12-04c]"`. A description containing the upper-case word
  that `live_default_tests` reads as "starts off" must not be used for a switch that is on.

Licence notice
- static: a friend receives `unseamless_coop.dll`, `unseamless_launcher.exe`, a README and a
  config. No licence text. `docs/PORT-2.7.2.0.md` says a distributed build must carry the game
  library's notice.
- static (licence files only; no source of the library was opened): the pinned checkout
  (`git/checkouts/fromsoftware-rs-*/5702315/` in the cargo home) holds `LICENSE-MIT-NON-AI`
  (first line `MIT NON-AI License`) and `LICENSE-ASL2-NON-AI` (first line
  `Apache NON-AI License, Version 2.0`) at its root, LF-only, no NOTICE file, no licence file in
  the crate folders. A second checkout of another revision sits next to it.
- static: `Cargo.lock` has 145 packages. The closure of `unseamless-coop` is 139, of `launcher`
  49. Four come from the pinned git revision. Nine registry packages of the closure are not
  extracted on this PC because they are never built for this target: `libc`, `regex`,
  `windows_aarch64_gnullvm`, `windows_aarch64_msvc`, `windows_i686_gnu`, `windows_i686_gnullvm`,
  `windows_i686_msvc`, `windows_x86_64_gnu`, `windows_x86_64_gnullvm`. Six extracted closure
  packages ship no licence-named file (`fxhash`, `iced-x86`, `pelite-macros`,
  `vtable-rs-proc-macros`, and the two `winapi-*-gnu` packages); the manifests of all six offer
  MIT. The extracted packages hold 229 licence-named files; with the fixed entries below that is
  238 files, 86 distinct texts once line endings are normalised, about 291 KB; the largest is
  12.5 KB; 8 contain CR.
- static: `hudhook-0.9.1/vendor/minhook/LICENSE.txt` (MinHook), `imgui-sys-0.12.0/third-party/*/
  imgui/LICENSE.txt` (Dear ImGui, four copies; `third-party/` also holds a plain file), `crates/unseamless-coop/assets/
  menu-font.LICENSE.txt` (the menu font) and the repo's own `LICENSE` are binary-form notices no
  crate manifest declares.
- static: `update::allowed_name("THIRD-PARTY-NOTICES.txt")` is true, and `check_and_apply`
  downloads, verifies and creates any listed file, so the launchers friends already have install
  a new file.
- static: `core.autocrlf=true` (system gitconfig); `publish.ps1` commits the updates worktree with
  `git add -A`. A text file with CRLF would be stored with LF and served with another SHA-256
  than the signed one; a friend's whole update would then fail.

Publishing and `run\`
- static: `scripts/win/publish.ps1` never touches `run\`. `scripts/win/stage-run.ps1` copies from
  `target\...\release` with no hash check, writes serial 9223372036854775807 (so `run\` never
  updates itself: an update there would force the friends' join settings onto the host), runs
  `cargo run ... check_config` without `--offline`, then the launcher with `--check`.
- static: `crates/launcher/src/standalone.rs`: a running game makes the launcher stop ("ELDEN
  RING is already running") before the update step; `--check` skips the update and returns
  before the game is started. `--update-only` with the game running ends in a message box.
- static: `publish.ps1` has an `exit 0` in its "GitHub's cache still serves the previous one"
  branch; the friend check compares only the two binaries.

Settings
- static: `update::apply_settings` inserts each direct key of a `[settings.set.<section>]` table.
  `probes` is one key of `debug`, so `[settings.set.debug.probes]` replaces the whole table. The
  comments say "merged key by key"; the only test covers a flat key.
- static: `cmd_pack` falls back to empty settings when `dist/friend-settings.toml` cannot be
  read. The friend zip's config is a copy of the host's config (`--config`, default `run\...`)
  with the settings applied; the host's config has `drive_create`, `drive_fire_solo`,
  `drive_establish_handler`, `fabricate_slot_array` and `force_netsession_ready` set true.
- static: plain settings are written to `launcher.log` with their values, and that log is posted
  to the group's log channel.

## Decisions

Critic problems (C1-C7), each checked against the code and, where it is about the game, the image.

- **C1 - the verdict was gated on the side channel being linked. ACCEPTED.** Real: the decoder
  drops frames of another wire version, `linked` never turns true, and the driver fails after
  20 s with an invisible toast, although both lobby tokens arrived in the first second or two.
  Changed: the verdict is a pure function of (our build, what the lobby says about the partner).
  It is recomputed in `run_session` whenever the lobby reading changes, before and after the
  link. The handshake-timeout branch adds one line naming the mismatch as the likely cause.
  Nothing on the exit path cancels a notice: a notice lives in `build_info`, not in the session,
  and ends only by being shown twice, by a later "builds match", by a different notice taking
  its place, by the queue refusing it 30 times, or at once when `build_warning` is off or the
  message functions are not armed.
- **C2 - a final verdict per session and a process-global partner token. ACCEPTED.** Real on both
  counts: the host's `run_session` survives the guest's restart (it would never re-judge), and a
  driver past its stale check can run one more exchange after a newer session started. Changed:
  no static. The partner reading is a field of `LobbyDiscovery` (owned by one driver thread, gone
  with the session). The host arm reads "no partner" when no other member is in the lobby, so a
  returning guest goes `Unknown` then its new token, and every change is judged again, with a
  `coop: builds match` line when the friend has updated. Reports into `build_info` carry the
  session generation and an older generation is ignored. The overlay banner uses its own id
  (`coop-build`), set and cleared by the verdict, and both version banners are cleared when a new
  session starts (instead of in `fail_session`, so the reason stays visible until the retry).
- **C3 - "shown" in the log did not mean shown. ACCEPTED.** Real (static, game image, see "What
  is true today"). Changed: `coop_messages::show` returns the queue's answer and logs `shown`
  only for 1. `build_info` retries a refused notice every 2 s, at most 30 times, logs each
  outcome with its own `build:` lines, and shows an accepted notice a second time once a game
  session exists (vanilla messages are hidden there, so nothing more important can empty the
  queue) or after 45 s at the latest.
- **C4 - "older build" inferred from absence after one write. ACCEPTED.** Real: the host write was
  latched even when it failed, the guest's write has no result, and one lost write would put a
  false "friend's build is older" on screen in every session between equal builds. Changed: no
  timer. The host writes `usc_build` at lobby creation (next to `usc_ver`, so every joiner gets
  it with the first lobby data) and repeats until `SetLobbyData` answers true. The guest writes
  its member data and re-writes until it reads back. "Older" is decided only with a positive
  control from the same delivery path: host side the member's `usc_rest` is present and its
  `usc_build` empty, guest side `usc_ver` is present and `usc_build` empty, for 5 consecutive
  readings. No control: the partner's build is `Unknown`, one log line, nothing on screen.
  A host whose first write failed writes again once a second while it still waits for a guest
  (from `poll`), so the token is on the lobby before anyone can read `usc_ver` without it.
- **C5 - texts longer than anything seen working, with a non-ASCII dash. ACCEPTED.** Every
  on-screen text is ASCII and at most 60 characters, the instruction included; numbers are
  dropped when they would not fit. A unit test asserts both for every variant. Log lines keep
  the full tokens.
- **C6 - staging `run\` before the push with no way back; `exit 0` skips the last print; the
  friend check false-fails with the game running. ACCEPTED.** Staging stays before the push (so
  the host's own launcher check gates the publish, and it takes two failures to end up
  inconsistent), but `run\`'s current release files are saved first and put back, hash-verified,
  when anything fails before the push is confirmed. The state of `run\` is printed before the
  GitHub wait, in the cache-lag exit and at the end. The friend check is skipped with a yellow
  line, not failed, when the game is running, and its launcher run has a time limit.
- **C7 - "no new trigger slows builds" was wrong for the serial. ACCEPTED.** The variable is set
  only around the release build and removed before the tests. Cost stated plainly: every publish
  recompiles the DLL crate once (release profile, LTO), and the next plain release build
  recompiles it once more back to `dev`. The test-profile build is not affected.
- **Critic's correction on the proof text. ACCEPTED.** A line of `live-switches.txt` reads
  `build_warning = on    # ...`.

Changes made on re-verifying the design's own claims (not raised by the critic)

- **The exchange is its own function with its own timer** (`LobbyDiscovery::exchange_build`),
  called from `run_session`, not code inside `exchange_game_lobby`. The session spec of this
  batch rewrites parts of `exchange_game_lobby` (it adds and clears `usc_*` values) and the
  guest arm's early returns would skip anything placed below them. `usc_build` is never cleared
  while a lobby lives; it dies with the lobby.
- **The notice builder fails closed.** The design skipped any registry package whose folder is
  missing ("not built here") and only counted it. A cleaned cargo cache would then silently drop
  notices. Now a missing folder is an error unless the package is on a short named list of
  packages never built for this target (the nine above). The rule "for `... OR MIT` take only the
  MIT file" is dropped: every licence-named file is taken and identical texts are printed once.
- **The game library's manifests are not parsed.** The builder takes every licence-named file
  found in the pinned checkout (root and member folders), which today is exactly the two NON-AI
  texts, and lists the four packages by the names in `Cargo.lock`.
- **The DLL hash helper lives in `build_check`**, not in `unseamless-core/src/crypto.rs`, whose
  subject is the password-keyed hashes and their domain separation.
- **`build_info` logs its own proof lines.** Two other specs of this batch also change
  `coop_messages::show` (its return value, its log text). This spec needs only "returns whether
  the game's queue took it" and `can_show()`. If that return value already exists when this is
  implemented, use it as it is.
- **Privacy.** The `build:` line prints the hash and size of the DLL, never its path (a path holds
  the Windows user name). A partner's token is text from another PC: it is cut to 96 characters
  and every character outside `[A-Za-z0-9._|-]` is replaced before it is logged.
- **The host's publish retry runs while it waits, not only in the session loop.** As first
  written, a failed `SetLobbyData` at lobby creation was retried only from `run_session`, which
  starts when a guest is already in the lobby and reading `usc_ver`. The retry now also runs
  from `LobbyDiscovery::poll` (`Role::Hosting`), once a second.
- **Every `run_session` starts from a clean reading** (`forget_partner_build`). Today a
  `LobbyDiscovery` lives for one session, so this changes nothing; under spec 01 a host keeps it
  across guests, and a reading of the last guest must not be judged against the next one.
- **The put-back copies only what differs.** A guard that stops staging before anything was
  copied (the game was started in between) must not try to overwrite a DLL the game holds open.
- **The game library's checkout is looked up by repository name and commit**, not by commit
  prefix across every checkout in the cargo home.
- **A package without a licence file must offer MIT**, because the MIT text is what the notices
  file prints for that list; anything else is an error instead of a silent gap.
- Confirmed again: `--check` starts nothing and skips the update; `allowed_name` accepts the
  notices file name; both lobby directions are live; `.git/logs/HEAD` and `.git/packed-refs`
  exist and reflogs are on; the repo has no `.gitattributes`; `dist/updates-branch` is a worktree
  whose commits do not touch the main work tree's `HEAD` log.

### Landing next to spec 01

Both specs are written against today's tree. Whichever lands second merges by these rules:

- `coop_messages::show`: one function. If spec 01 landed first, keep its `show` as it is (it
  already returns the queue's answer, does not depend on `ARMED`, and logs
  `coop_messages: shown (queued={bool}): {text}`); add only `can_show()` and `in_any_session()`
  from A4, with `can_show()` being the precondition that `show` then has (`BASE` set and both
  prologues, no `ARMED`). If this spec landed first, spec 01 replaces A4's two log lines with its
  one. Nothing in this spec reads those lines: its proof uses the `build:` lines.
- `run_session`: the calls of B2 go to the same places in either shape of the function
  (`discovery` owned or `&mut`). `LobbyDiscovery::start`: add the fields of B1 to whatever
  parameter list it has.
- `Live`, `LIVE_NAMES`, `LIVE_ON`: `BuildWarning` goes after the last entry present at that
  moment. `LIVE_FILE_STAMP`: one new value for the build that carries the new switches; if spec
  01 already set `"[defaults 2026-12-05a]"` and that build was never published, keep it,
  otherwise take the next free letter.
- Nothing else overlaps: this spec does not touch `exchange_game_lobby`, `LobbyDiscovery::leave`, `usc_game`,
  `usc_dest`, `usc_pw` or the session drivers.

### What stays as it is on the first-session path

Open World, the connect key, the lobby search, the join, the side-channel handshake and its 20 s
limit, `exchange_game_lobby`, the game-level join and every message the game shows today are
untouched. Added on that path: one more `SetLobbyData` at lobby creation, one member-data write
by the guest, reads of both once a second, and log lines. `show` gains a return value its
existing callers ignore.

## Changes

Source files are CRLF and not rustfmt-clean: match the surrounding style. No new dependency in
any crate; `Cargo.lock` does not change. No new game function is called and no new hook is
installed: the only game functions involved are the two that `coop_messages::show` already
byte-checks before every call (`0x1408122D0`, prologue `48 83 EC 38 44 0F B7 D1`;
`0x140676BA0`, prologue `48 89 4C 24 08 57 48 83 EC 30`). The first one is now declared with
the byte it returns. No character position is written, no save is touched, nothing is written
into the game folder.

### A. Build identity

#### A1. `crates/unseamless-coop/build.rs`

Replace `emit_build_id`; keep `run_git` but give it the repo root as working directory
(`.current_dir(&root)`). `root` is `PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("..").join("..")`,
**not** canonicalized (`std::fs::canonicalize` returns a `\\?\` path on Windows, which git and
cargo's change tracking handle badly). Update the comment in `main` (source edits now re-run the
script on purpose; they recompile the crate anyway). The existing
`println!("cargo:rerun-if-changed=build.rs")` in `main` stays; the two lines for
`../../.git/HEAD` and `../../.git/index` go.

1. Build inputs, as paths relative to the repo root with `/`:
   directories `crates/unseamless-coop/src`, `crates/unseamless-coop/assets`,
   `crates/unseamless-core/src` (walked recursively with `std::fs::read_dir`, every regular
   file); files `crates/unseamless-coop/build.rs`, `crates/unseamless-coop/Cargo.toml`,
   `crates/unseamless-core/Cargo.toml`, `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`,
   `.cargo/config.toml`.
2. `src8`: sort the file paths (byte order). Hand-written FNV-1a 64 (offset basis
   `0xcbf29ce484222325`, prime `0x100000001b3`) over, for each file: the path bytes, one `0`
   byte, the file length as `u64` little-endian, the file bytes (raw, no line-ending change).
   Fold: `(h >> 32) ^ (h & 0xffff_ffff)`, printed `{:08x}`. If any input cannot be read:
   `println!("cargo:warning=...")` naming it and `src8 = "nohash00"`. Std only.
3. `cargo:rerun-if-changed=<root>/<path>` for each directory (as a directory: cargo then watches
   every file in it) and each file of step 1 that exists. Git: `git rev-parse --absolute-git-dir`
   gives the git dir `G`; `git rev-parse --git-common-dir` gives the common dir `C`, which may
   come back relative (`.git`): join a relative answer onto `root`. Emit `G/HEAD` and
   `G/logs/HEAD`, `C/packed-refs` and, when the first line of `G/HEAD` reads `ref: <name>`,
   `C/<name>`; each only if it exists. **Never emit a path that does not exist** (cargo would
   re-run the script on every build). `.git/index` is dropped (`git status` itself rewrites it).
   When either git call fails: no git paths.
4. `sha7` = `git rev-parse --short=7 HEAD`, else `nogit`. `dirty` = non-empty output of
   `git status --porcelain --untracked-files=all -- <the ten paths of step 1>` (exactly the
   hashed set, so every change that can flip the flag also re-runs the script).
5. `cargo:rustc-env=UNSEAMLESS_BUILD_ID=<sha7>[-dirty]-<src8>`.
6. `cargo:rerun-if-env-changed=UNSEAMLESS_RELEASE_SERIAL`. `UNSEAMLESS_RELEASE` = the variable
   parsed as `u64` and printed in decimal when it is 1 to 18 digits, else `dev`.
   `cargo:rustc-env=UNSEAMLESS_RELEASE=<that>`.

`crates/dx12-harness/build.rs` keeps its own copy (not shipped): unchanged.

#### A2. New `crates/unseamless-core/src/build_check.rs` (+ `pub mod build_check;` in `lib.rs`, before `config`)

Pure, host-tested. No game, no Windows.

```rust
pub const TOKEN_MAX: usize = 96;      // longest token accepted or logged
pub const NOTICE_MAX: usize = 60;     // longest on-screen text
pub const OLDER_AFTER: u32 = 5;       // readings with the control key present and no token

pub struct Build { pub release: String, pub id: String, pub dll: String }
pub enum Partner { Unknown, Older, Token(String) }
pub enum Verdict { Unknown, Same, Differ(String) }   // Differ carries the on-screen text
```
(all `Debug, Clone, PartialEq, Eq`)

- `dll_id(bytes: &[u8]) -> String`: the first 16 lower-case hex characters of SHA-256 (`sha2`,
  already a dependency of the core crate).
- `token(b: &Build) -> String`: `1|<release>|<id>|<dll>`.
- `parse(text: &str) -> Option<Build>`: at most `TOKEN_MAX` characters, exactly four `|`-separated
  fields, the first `1`, the others non-empty and made of `[A-Za-z0-9._-]`.
- `clean(text: &str) -> String`: at most `TOKEN_MAX` characters, every character outside
  `[A-Za-z0-9._|-]` replaced by `?` (for log lines).
- `observe(absent: &mut u32, partner_present: bool, token: &str, control_present: bool) -> Partner`:
  no partner: `*absent = 0`, `Unknown`. Token not empty: `*absent = 0`, `Token(clean(token))`.
  Control present: `*absent += 1` (saturating), `Older` once it is `>= OLDER_AFTER`, else
  `Unknown`. Otherwise `*absent = 0`, `Unknown`.
- `verdict(ours: &Build, partner: &Partner) -> Verdict`:
  `Unknown` -> `Unknown`. `Older` -> `Differ(notice(ours, None))`. `Token(t)`: when `parse(t)` is
  `None`, `Differ` with `A_SHORT` if the first field is a number above 1 (a newer token format:
  we are the older side), else `C_SHORT`. When it parses: `Same` if both `dll` are not `unknown`
  and equal, or if either is `unknown` and `release` and `id` are both equal; else
  `Differ(notice(ours, Some(&theirs)))`.
- `notice(ours: &Build, theirs: Option<&Build>) -> String`, always ASCII and `<= NOTICE_MAX`:

  | case | text |
  |---|---|
  | both releases are numbers, ours lower | `Your mod is old (17 vs 18). Restart the launcher.` (`A_LONG`) |
  | both numbers, ours higher | `Friend's mod is old (17 vs 18). Friend: restart launcher.` (`B_LONG`) |
  | exactly one side is `dev` | `Mod builds differ (dev vs 18). Co-op may misbehave.` (`C_LONG`, ours first) |
  | same number or both `dev`, different DLL | `Mod builds differ. Co-op may misbehave.` (`C_SHORT`) |
  | `theirs` is `None` (older build, no token) | `Friend's mod is out of date. Friend must restart launcher.` (`B_SHORT`) |
  | a long form would exceed 60 | `Your mod is out of date. Restart the launcher.` (`A_SHORT`), `B_SHORT` or `C_SHORT` |

  In `A_LONG` and `B_LONG` the older number is printed first. A long form is used only when
  it fits; the numbers are release serials. The rule, in order: (1) `theirs` is `None`:
  `B_SHORT`. (2) both `release` strings parse as `u64` and the numbers differ: `A_LONG` when
  ours is lower, `B_LONG` when ours is higher (too long: `A_SHORT` / `B_SHORT`). (3) the two
  `release` strings differ in any other way (one is `dev`, or a string that is neither):
  `C_LONG` with both strings as they are, ours first (too long: `C_SHORT`). (4) the strings are
  equal: `C_SHORT`.
- `name(b: &Build) -> String`: `build 18` or `dev build`.

Notice delivery, also pure (time is a `u64` of milliseconds handed in):

```rust
pub const RETRY_MS: u64 = 2_000;          // between tries after a refusal
pub const MAX_REFUSED: u32 = 30;          // then give up
pub const REPEAT_MIN_MS: u64 = 20_000;    // earliest second showing
pub const REPEAT_ANYWAY_MS: u64 = 45_000; // second showing even without a game session
pub const REARM_MS: u64 = 60_000;         // the same text is not armed again sooner

pub struct Delivery {
    generation: u64,           // the highest session generation that reported
    text: Option<String>,      // the notice being delivered; None: nothing pending
    accepted: u8,              // showings the queue took for `text` (0 or 1 while pending)
    first_accept_ms: u64,
    next_try_ms: u64,
    refused: u32,              // refusals since the last acceptance
    last_text: Option<String>, // the text armed last (pending or finished), for REARM_MS
    last_armed_ms: u64,
}
pub enum Reported { Ignored, Armed, Pending, TooSoon, Cleared, Nothing }
```
All time differences use `saturating_sub`.
- `const fn new()` (all zero / `None`), so it can sit in a `static Mutex<Delivery>`.
- `report(&mut self, generation: u64, text: Option<&str>, now_ms: u64) -> Reported`:
  `generation < self.generation`: `Ignored`, nothing changes. Otherwise store the generation.
  `Some(t)`: `Pending` when `self.text` is `t` (delivery goes on untouched); `TooSoon` when
  `self.last_text` is `t` and `now_ms - last_armed_ms < REARM_MS`; else arm: `text = t`,
  `accepted = 0`, `refused = 0`, `next_try_ms = now_ms`, `last_text = t`,
  `last_armed_ms = now_ms`, return `Armed` (a different text that was pending is replaced).
  `None`: `last_text = None`, `accepted = 0`, `refused = 0`; `Cleared` when a text was pending
  (it is dropped), else `Nothing`.
- `due(&self, now_ms: u64, in_game_session: bool) -> Option<&str>`: the text when one is
  pending, `now_ms >= next_try_ms`, and either `accepted == 0`, or
  (`now_ms - first_accept_ms >= REPEAT_MIN_MS` and `in_game_session`), or
  `now_ms - first_accept_ms >= REPEAT_ANYWAY_MS`.
- `accepted(&mut self, now_ms: u64) -> u8`: nothing pending: 0. Else `accepted += 1`,
  `refused = 0`; on the first: `first_accept_ms = now_ms`, `next_try_ms = now_ms`; on the second:
  `text = None`. Returns the count (1 or 2).
- `refused(&mut self, now_ms: u64) -> (u32, bool)`: `refused += 1`; at `MAX_REFUSED`:
  `text = None`, return `(refused, true)`; else `next_try_ms = now_ms + RETRY_MS`, return
  `(refused, false)`. The count restarts after an acceptance, so the second showing has its own
  30 tries.
- `drop_pending(&mut self)` (`text = None`; `last_text` stays, so the same text is not armed
  again within 60 s), `pending(&self) -> bool`.

#### A3. New `crates/unseamless-coop/src/build_info.rs` (+ `mod build_info;` in `lib.rs`, after `mod boss_rules;`)

```rust
pub const STAMP: &str = concat!("USC-STAMP release=", env!("UNSEAMLESS_RELEASE"), " id=", env!("UNSEAMLESS_BUILD_ID"), ";");
static OURS: OnceLock<Build>;                 // release, id, dll (16 hex or "unknown")
static NOTICE: Mutex<Delivery> = Mutex::new(Delivery::new());
static PENDING: AtomicBool;                   // cheap early-out for the per-frame tick
static START: OnceLock<Instant>;              // the clock behind now_ms
```
The text `USC-STAMP release=` must appear in no other literal of the DLL (not in a log format,
not in a doc string that ends up in a panic message; comments are fine). The literal stays whole
in the DLL because `init` passes `STAMP` as a `&str` argument to the log call; do not write its
parts into a format string. If a future compiler ever drops or splits it, `pack` refuses
(A5) and nothing ships.

- `init(module: usize)`: own `GetModuleFileNameW` call (as `mods::self_dir` does), `std::fs::read`
  of that file, `dll = build_check::dll_id(&bytes)`; on any failure `dll = "unknown"`, size 0.
  Store `OURS`. Log, at info, exactly one line with the whole literal passed as an argument:
  `build: {STAMP} dll_sha256={dll} size={n}`. **Never log the path.**
- `ours() -> Build` (if `init` never ran: release and id from the `env!` values, `dll = "unknown"`),
  `token() -> String`.
- `fn now_ms() -> u64`: `START.get_or_init(Instant::now).elapsed().as_millis() as u64`.
- `report(generation: u64, text: Option<&str>)` (driver thread): `NOTICE.lock()` (blocking; a
  poisoned lock is taken with `into_inner`), `Delivery::report(generation, text, now_ms())`,
  `PENDING.store(pending())`, release the lock, and log by result: `Armed` ->
  `build: mismatch notice armed: {text}`; `Cleared` ->
  `build: mismatch notice cleared (the builds match now)`; `TooSoon` -> `build: mismatch notice
  not armed again (same text within 60 s)`; the others: nothing.
- `tick()` (game thread, every frame; the whole body in
  `let _ = catch_unwind(AssertUnwindSafe(|| { ... }))` like `coop_messages::tick`):
  1. `PENDING` false: return.
  2. `NOTICE.try_lock()`: `WouldBlock`: return (next frame); `Poisoned`: take it with
     `into_inner`. The guard is held to the end of the tick, across the `show` call: the driver
     thread's `report` then waits a few microseconds at most, and no acceptance or refusal can be
     lost between the call and its count. `show` does not call back into `build_info`.
  3. `due(now, crate::coop_messages::in_any_session())` gives no text: return.
  4. `!crate::solo_rules::live_build_warning()`: `drop_pending()`, log once
     `build: mismatch notice not shown (build_warning is off): {text}`, return.
  5. `!crate::playstate::in_gameplay()`: return (a loading screen or the title; the try is not
     counted).
  6. `!crate::coop_messages::can_show()`: `drop_pending()`, log
     `build: mismatch notice not shown (the game's message functions are not armed): {text}`,
     return (final: no retry).
  7. `crate::coop_messages::show(&text)`:
     true -> `accepted()`, log `build: mismatch notice accepted by the game's message queue
     (showing {n} of 2): {text}`;
     false -> `refused()`, log `build: mismatch notice refused by the game's message queue
     (try {n} of 30)` for n = 1 and every 5th, and on give-up
     `build: mismatch notice given up after 30 refusals: {text}`.
  8. Update `PENDING` from `pending()` (also on the early returns of steps 4 and 6).
  The text is cloned out of `due` before steps 4-7 so the `&mut` calls are free.
  Each refused try leaks one small MenuString and its text, as every `show` does on purpose (the
  queue may keep the pointer): at most 60 per notice (30 per showing).
  With `gameplay.solo_rules` off the co-op modules are not installed, `module_ticks` does not
  run and nothing is shown; the `coop:` and `armed` log lines are still written.

`app.rs` `init_subsystems`: call
`crate::build_info::init(crate::SELF_MODULE.load(std::sync::atomic::Ordering::Relaxed))`
right after `crate::logger::init(config, base);` (the init thread, off the loader lock; the
file read and hash take a few milliseconds).
`diag.rs` build section: add `.field("release", ...)` and `.field("dll_sha256", ...)` from
`build_info::ours()`, after the existing `build_id` field.
`features/session_actions.rs` `module_ticks`: add `crate::build_info::tick();` directly after
`crate::coop_messages::tick();`, with a one-line comment like its neighbours
(`// A build mismatch notice waiting for the game's message line.`).

#### A4. `crates/unseamless-coop/src/coop_messages.rs`

(If spec 01 landed first, see "Landing next to spec 01": only `can_show` and `in_any_session`
are added.)

- `pub fn can_show() -> bool`: `BASE != 0 && ARMED && code_reads(base + SHOW_OFFSET,
  &SHOW_PROLOGUE) && code_reads(base + MENU_STRING_OFFSET, &MENU_STRING_PROLOGUE)`, in that order
  (the `BASE` and `ARMED` tests come first so no prologue is read at `0 + offset`). This is
  exactly the test `show` makes today; `show` now calls `can_show()` instead of repeating it, so
  the two cannot drift.
- `show(text: &str) -> bool`. Declare the game function as
  `extern "win64" fn(u16, u8, *mut u8, u8) -> u8` (it answers in AL: 1 queued, 0 not).
  `!can_show()`: the existing `(not shown on screen)` line, return false (no allocation, no
  call). Answer 1: the existing `coop_messages: shown: {text}` line, return true. Answer 0: log
  `coop_messages: refused by the game's message queue: {text}`, return false. Same two byte
  checks, no new address. `OWN` is set and cleared around the call as today.
- `any_session` becomes `pub(crate) fn in_any_session()`; its one caller (`drop_it`) is renamed
  with it.
- The existing callers (`tick()` here, `ending.rs`, `flag_sync.rs`, `travel.rs`) call `show` as
  a statement and ignore the answer; their behaviour is unchanged.

#### A5. `crates/launcher/src/release.rs`, the stamp and the label

- `fn stamp_of(dll: &[u8]) -> Option<(String, String)>` (release, id): find the first occurrence
  of the bytes `USC-STAMP release=`, take the following bytes up to the first `;` (at most 80;
  no `;` within 80: `None`), require ASCII, split once at ` id=`; both halves non-empty.
- `fn label_for(serial: u64, id: &str, text: Option<&str>) -> String`: `build {serial} ({id})`,
  or `build {serial}: {text}` with `--label`.
- Order inside `cmd_pack` (everything up to the stamp check writes nothing but, as today, an
  already existing `dist\`):
  1. as today: paths, signer, the launcher's key check, the DLL bytes, `group_password`.
  2. new: parse `--config` into a `toml::Table` (`base`); read `dist/friend-settings.toml`
     (required, E2); `check_friend_config(&base, &friend_settings.set)?` (E2).
  3. as today: the secret and `settings`.
  4. new: `notices::build(&root, &cargo_home)?` and its console line (C2).
  5. as today: `create_dir_all(&out)`, `last`, `serial`.
  6. new: `stamp_of(&dll)`; it must exist and its release must equal `serial` in decimal.
     Otherwise `Err("unseamless_coop.dll is stamped release=<found|none>, not <serial>: build it
     with UNSEAMLESS_RELEASE_SERIAL=<serial> (publish.ps1 does this); nothing was written")`.
     `let label = label_for(serial, &id, flag(args, "--label").as_deref());`
  7. as today from `let release = ...` on, with the `files` list of C2.
- Remove the `git rev-parse` call (`Command` stays imported for `tar`).
- `update::Manifest::label`'s doc comment: `"build 3 (b743c18-1a2b3c4d)"`.

### B. Mismatch warning (wire `VERSION` 8 and `Hello` are not touched)

#### B1. `crates/unseamless-coop/src/steam.rs`

New, next to the other keys:

```rust
/// Build identity (docs/plans/2026-12-04/05-...): the host's token as lobby data, a guest's as
/// its member data. Never cleared while the lobby lives.
const LOBBY_KEY_BUILD: &str = "usc_build";
const MEMBER_KEY_BUILD: &str = "usc_build";
const BUILD_EXCHANGE: Duration = Duration::from_secs(1);
```
New `LobbyDiscovery` fields, initialised in `start`:

| field | start value | meaning |
|---|---|---|
| `build_at: Option<Instant>` | `None` | when `exchange_build` last ran |
| `build_pub_at: Option<Instant>` | `None` | host: when `usc_build` was last written |
| `build_sent: bool` | `false` | host: `SetLobbyData` answered true; guest: our token read back |
| `build_writes: u32` | 0 | writes of our token made so far |
| `build_ticks: u32` | 0 | guest: exchange ticks that ended without a read-back |
| `build_absent: u32` | 0 | `observe`'s counter |
| `build_blank: u32` | 0 | readings with a partner but neither token nor control key |
| `partner_build: unseamless_core::build_check::Partner` | `Unknown` | the last reading |

Two small free helpers (copy the text out at once; a null pointer or an unset key is `""`; the
text is trimmed):
`fn lobby_text(mm: &Matchmaking, lobby: u64, key: &str) -> String` and
`fn member_text(mm: &Matchmaking, lobby: u64, user: u64, key: &str) -> String`
(`CString::new(key)`, the resolved `get_lobby_data` / `get_member_data`, `CStr::from_ptr` copied
before the next Steam call, as `exchange_game_lobby` does).

New methods, each small and separate from `exchange_game_lobby`. All run on the co-op driver
thread, like every other `LobbyDiscovery` method.

- `fn host_publish_build(&mut self, lobby: u64)`: returns at once when `build_sent`, or when
  `build_pub_at` is less than `BUILD_EXCHANGE` old. Else: stamp `build_pub_at`,
  `ok = set_lobby_data(&self.mm, lobby, LOBBY_KEY_BUILD, &crate::build_info::token())`,
  `build_writes += 1`, `build_sent = ok`, and log
  `coop: published our build on our lobby (usc_build={token}, ok={ok})` when `ok`, or when
  `build_writes` is 1 or 10 (so a failing write logs twice, not every second).
  Called from three places:
  1. `poll_create`, directly after the `usc_ver` write (the first write; one added line there);
  2. `poll`, `Role::Hosting` arm, before `poll_host_members` (the retry while waiting for a
     guest; `poll` runs every 250 ms, the method paces itself to one write a second);
  3. `build_host`, step 1 (the retry during a session).
- `pub fn forget_partner_build(&mut self)`: `partner_build = Unknown`, `build_absent = 0`,
  `build_blank = 0`. No log. `build_sent` and the write counters stay (the lobby still holds our
  token).
- `pub fn exchange_build(&mut self)`: at most once per `BUILD_EXCHANGE` (own timer `build_at`,
  stamped like `game_lobby_at`). `Role::Hosting { lobby }` -> `build_host(lobby)`;
  `Role::Joined { lobby }` -> `build_guest(lobby)`; other roles: nothing.
- `fn build_host(&mut self, lobby: u64)`:
  1. `host_publish_build(lobby)`.
  2. Find the first member that is not `self_id` and not 0 (`get_num_members`,
     `get_member_by_index`, as `poll_host_members` does). None:
     `judge_partner(false, "", false, "usc_rest")`. Else
     `judge_partner(true, &member_text(.., member, MEMBER_KEY_BUILD), !member_text(.., member, MEMBER_KEY_REST).is_empty(), "usc_rest")`.
- `fn build_guest(&mut self, lobby: u64)`:
  1. Only while `!build_sent`, with `token = crate::build_info::token()`:
     a. `member_text(lobby, self_id, MEMBER_KEY_BUILD) == token`: confirmed (see c).
     b. else, when `build_ticks < 10` or `build_ticks % 30 == 0`: `set_member_data(lobby,
        MEMBER_KEY_BUILD, token)` (it returns nothing), `build_writes += 1`, and read back once
        more at once; equal: confirmed.
     c. confirmed: `build_sent = true`, log
        `coop: published our build as member data (usc_build={token}, read back after {build_writes} write(s))`.
     d. not confirmed: `build_ticks += 1`; when it becomes exactly 10, warn once
        `coop: our build does not read back from the lobby after 10 writes (usc_build)`.
     So: a write on each of the first 10 ticks, then one every 30 s, until it reads back.
  2. `judge_partner(true, &lobby_text(.., LOBBY_KEY_BUILD), !lobby_text(.., LOBBY_KEY_VERSION).is_empty(), "usc_ver")`.
- `fn judge_partner(&mut self, present: bool, token: &str, control: bool, control_key: &'static str)`:
  1. `present && token.is_empty() && !control`: `build_blank += 1`, and when it becomes exactly
     10 log once
     `coop: the partner's build is still unknown after 10 readings (no usc_build and no {control_key} from it)`.
     Anything else: `build_blank = 0`. Nothing is shown for it.
  2. `let now = build_check::observe(&mut self.build_absent, present, token, control);`
  3. `now == self.partner_build`: return. Else store it and log one of
     `coop: read the partner's build (usc_build={token})` (the cleaned token),
     `coop: the partner publishes no build (usc_build empty for 5 readings, {control_key} present): an older build`,
     `coop: the partner's build is unknown (no partner in the lobby, or its lobby data has not arrived)`.
- `pub fn partner_build(&self) -> &Partner`.

#### B2. `crates/unseamless-coop/src/coop.rs`

- `use unseamless_core::build_check::{self, Build, Partner, Verdict};`
- `const BANNER_BUILD: &str = "coop-build";`. `leave()` and `start_session()` call
  `clear_banner(BANNER_BUILD)`; `start_session()` also calls `clear_banner(BANNER_VERSION)`
  (both next to the `BANNER_SESSION` line each function already has).
- `run_session`, before the loop (next to `let mut linked = false;`):
  `discovery.forget_partner_build();`, `let our_build = crate::build_info::ours();`,
  `let mut partner_seen = Partner::Unknown;`, `let mut build_verdict = Verdict::Unknown;`.
- In the loop, directly after `discovery.exchange_game_lobby();`:
  ```rust
  discovery.exchange_build();
  if *discovery.partner_build() != partner_seen {
      partner_seen = discovery.partner_build().clone();
      let v = build_check::verdict(&our_build, &partner_seen);
      if v != build_verdict {
          build_verdict = v;
          note_build_verdict(generation, &our_build, &partner_seen, &build_verdict, linked);
      }
  }
  ```
  This runs on every pass, linked or not, and before `update_link_status`; `linked` here is the
  value the previous pass left (it only labels the log line).
- New `fn note_build_verdict(generation: u64, ours: &Build, partner: &Partner, verdict: &Verdict, linked: bool)`:
  - `Same`: info `coop: builds match (dll {h16}, {name}; linked={linked})` (`h16` is
    `ours.dll`, `name` is `build_check::name(ours)`);
    `build_info::report(generation, None)`; `if !stale(generation) { clear_banner(BANNER_BUILD) }`.
  - `Differ(text)`: warn
    `coop: BUILD MISMATCH - ours {our token}, partner's {token | none (older build)} (linked={linked}); notice: {text}`
    (`build_check::token(ours)`; the partner's cleaned token for `Partner::Token`, the words
    `none (older build)` for `Partner::Older`);
    `build_info::report(generation, Some(text))`;
    `if !stale(generation) { set_banner(BANNER_BUILD, Severity::Warning, text) }`.
  - `Unknown`: nothing (the steam line already says why). A pending notice is **not** cancelled:
    a friend who left to restart was the reason for it.
- The handshake-timeout branch, before `fail_session`: when `build_verdict` is `Differ`, warn
  `coop: the handshake never completed and the builds differ - that is the likely cause (see BUILD MISMATCH above)`.
- Nothing is added to the exit paths. The existing `coop: linked ... versions match` line and
  `update_link_status` stay as they are.

#### B3. `crates/unseamless-coop/src/solo_rules.rs`

Append at the END of all three (sizes 90 -> 91, or the current size + 1 if other specs of this
batch landed first):
- `enum Live`: `BuildWarning`.
- `LIVE_NAMES`: `("build_warning", "a player whose partner runs another mod build is told on the game's message line who must restart the launcher (build_info.rs); the log lines are written either way")`.
- `LIVE_ON`: one more `const { AtomicBool::new(true) }`.
- `LIVE_FILE_STAMP`: a value not used before (`"[defaults 2026-12-05a]"`, or the next free letter;
  one bump covers every switch added in the same build).
- `pub fn live_build_warning() -> bool { live(Live::BuildWarning) }`.
The switch gates the on-screen message only. `live_default_tests` keeps passing: the description
does not contain the word it reads as "starts off".

### C. `THIRD-PARTY-NOTICES.txt`

Built at pack time from the cargo cache and the repo, never committed: the text always belongs
to the pinned revision, nothing of the library enters the repo, `target/` and `dist/` are
git-ignored.

#### C1. New `crates/launcher/src/notices.rs` (`#[path = "notices.rs"] mod notices;` in `release.rs` only)

```rust
pub const FILE: &str = "THIRD-PARTY-NOTICES.txt";
const SHIPPED: [&str; 2] = ["unseamless-coop", "launcher"];
const REQUIRED: [&str; 7] = ["hudhook", "imgui-sys", "ilhook", "pelite", "windows", "eldenring", "fromsoftware-shared"];
const NEVER_BUILT_HERE: [&str; 9] = ["libc", "regex", "windows_aarch64_gnullvm", "windows_aarch64_msvc",
    "windows_i686_gnu", "windows_i686_gnullvm", "windows_i686_msvc", "windows_x86_64_gnu", "windows_x86_64_gnullvm"];
const MAX_LICENCE_FILE: u64 = 64 * 1024;
const MAX_TOTAL: usize = 2 * 1024 * 1024;
pub fn build(root: &Path, cargo_home: &Path) -> Result<(String, usize, usize), String>  // text, components, skipped
```
`cargo_home` is `%CARGO_HOME%` when set and not empty, else `%USERPROFILE%\.cargo` (resolved in
`cmd_pack`; neither set is an error ending in `nothing was written`). Error texts name packages
and files relative to the cargo home or the repo, never an absolute path (publish output gets
pasted into chats).

1. Parse `Cargo.lock` with `toml` (`package`: `name`, `version`, optional `source`, optional
   `dependencies`). A dependency string is `name`, `name version` or `name version (source)`:
   resolve by name, and by version when one is given. Closure from each `SHIPPED` package, over
   every dependency edge in the lock (build and proc-macro dependencies included: listing too
   much is harmless, listing too little is not). Workspace members (no `source`) are covered by
   the repo's own `LICENSE`.
2. Registry packages (`source` starts with `registry+`): the folder is
   `<cargo_home>/registry/src/*/<name>-<version>/`. Missing and the name is in
   `NEVER_BUILT_HERE`: skipped and counted, unless a compiled library of that name
   (`lib<name>-<hash>.rlib` or `.rmeta`, with every `-` of the package name written `_`) lies in
   `<root>/target/x86_64-pc-windows-msvc/release/deps` or `<root>/target/release/deps`, which is
   the same error as below (it was built, so its notice is owed). Missing otherwise: error
   `<name>-<version> is in Cargo.lock but its source is not in the cargo cache: build once
   (cargo build --offline --release) and pack again, or, if it is never built for this target,
   add it to NEVER_BUILT_HERE in notices.rs; nothing was written`.
3. Licence-named files of a package folder (top level only): regular files whose lower-cased
   name starts with `license`, `licence`, `copying`, `notice`, `copyright` or `unlicense` and
   does not end in `.rs`. One over `MAX_LICENCE_FILE` is an error naming it. A package with none:
   read `package.license`, `package.authors`, `package.repository` from its `Cargo.toml` (parsed
   with `toml`; a registry package's manifest, never the game library's) and put it in the "no
   licence file" list. Its licence expression must contain the token `MIT` (split the expression
   at spaces, `/`, `(` and `)`); otherwise error
   `<name>-<version> ships no licence file and is not offered under MIT (<expression>): add its
   licence text by hand in notices.rs; nothing was written`. Today all six such packages offer
   MIT.
4. Git packages (`source` starts with `git+`): the commit is the text after `#`; the repository
   name is the last path segment of the URL before `?` or `#`, without a trailing `.git`
   (`fromsoftware-rs`). The checkout is the one folder
   `<cargo_home>/git/checkouts/<repository name>-*/<dir>` whose `<dir>` name is a prefix of that
   commit; none or more than one is an error naming the package and the commit. All git packages
   with the same source line share one checkout and one entry in the output. Walk it to depth 4,
   not entering `src`, `tests`, `examples`, `tools`, `target` or `.git`, and take every
   licence-named file; finding none is an error. **Only directory names and licence files are
   read there; no manifest and no source of the library.**
5. Fixed entries, each required (a missing one is an error): the repo's `LICENSE`;
   `crates/unseamless-coop/assets/menu-font.LICENSE.txt`; `vendor/minhook/LICENSE.txt` in the
   `hudhook` folder; every `third-party/<dir>/imgui/LICENSE.txt` that exists in the `imgui-sys`
   folder (entries of `third-party/` that are not folders, or have no such file, are passed
   over; at least one must be found); a
   paragraph for the Rust standard library (linked into both files, MIT OR Apache-2.0, the
   toolchain version read from `rust-toolchain.toml`). Every `REQUIRED` name must be in the
   closure and found.
6. Every text: UTF-8 (lossy), BOM stripped, CRLF and lone CR to LF, trailing blank lines cut.
   Identical texts are printed once, with every component and file name they came from.
7. Output order, fixed: a 4-line header naming the two shipped files; this mod's licence; the
   game library (its lock source line with the commit, the four package names and versions, then
   each of its licence texts); MinHook; Dear ImGui; the menu font; the Rust standard library; the
   registry groups sorted by their first component (name, then version); the "no licence file"
   list (name, version, licence expression, authors, repository) followed by the standard MIT
   permission notice and disclaimer (`const MIT_TEXT: &str` in `notices.rs`: the SPDX `MIT` text
   from "Permission is hereby granted" to the end, without a copyright line; the list above it
   names the copyright holders). No serial, no date, no path of this PC.
8. Self-check before returning: contains `MIT NON-AI License`, `Apache NON-AI License`, the
   lock's commit id, `Apache License` and `Permission is hereby granted`; contains no `\r`; is at
   most `MAX_TOTAL`. Any failure is an error ending in `nothing was written`.

#### C2. `crates/launcher/src/release.rs` `cmd_pack`

- Build the notices before anything is written (step 4 of the order in A5); print
  `notices: {n} components ({m} never built for this target, skipped)`.
- `files` becomes the DLL, the launcher and `(notices::FILE, bytes)`: the manifest, the release
  folder and the friend folder all take it from that one list. The array's element type becomes
  `(&str, &Vec<u8>)` with three entries; the two loops over it stay as they are.
- `friend_readme`: one more line, `- THIRD-PARTY-NOTICES.txt lists the open-source software in
  this build and its licences.`

### D. Publishing that also puts `run\` on the published build

#### D1. `scripts/win/stage-run.ps1`

- A `param(...)` block as the first statement (the header comment stays above it):
  `[string]$From = 'target\x86_64-pc-windows-msvc\release'`, `[string]$Manifest = ''`,
  `[string]$Label = 'local test build'`. Relative paths are resolved against the repo root (the
  script already does `Set-Location $root`).
- `function Read-ManifestFiles($path)`: returns one object per `[[file]]` table of an
  `update.toml` with its `name` and `sha256` (line by line: a line `[[file]]` starts an entry,
  `^name = "(.+)"$` and `^sha256 = "([0-9a-f]{64})"$` fill it; any other `[` line ends it). An
  entry without both values, or zero entries, is an error.
- Without `-Manifest`: as today (the two binaries from `-From`; the "is not built" message
  names `-From`).
  With `-Manifest`: every listed file must exist in `-From` (else an error naming it, before
  anything is copied); copy each to `run\` (creating folders for names with `/`), then require
  the SHA-256 of each file in `run\` to equal the manifest's; a difference is an error naming
  it. The guards run before the first copy, as today.
- Kept: both guards (game running, a launcher still open), the existing config, the maximum
  serial in `update-state.toml` (its `label` is now `-Label`), the log channel file.
- `check_config` runs as `cargo run -q --offline -p unseamless-core --example check_config`.
- Last line: `staged: run\ is on <label> (dll sha256 <16 hex>, verified against <manifest file>). Nothing was started.`
  or, without a manifest, `staged: run\ is on <label> (dll sha256 <16 hex>). Nothing was started.`
  `<16 hex>` is everywhere in both scripts the first 16 characters of
  `(Get-FileHash run\unseamless_coop.dll -Algorithm SHA256).Hash.ToLower()`: the same value the
  DLL prints as `dll_sha256=`. `<manifest file>` is the file name only (`update.toml`).

#### D2. `scripts/win/publish.ps1`

New order. Steps marked (new) or (changed); the rest is as today. The header comment of the
script is updated to the new steps. `Read-ManifestFiles` is repeated in this script (the two
scripts stay usable on their own). `stage-run.ps1` is called in-process
(`& (Join-Path $PSScriptRoot 'stage-run.ps1') ...`), so its `throw` reaches the `try` of step 7.

1. (new) **Guards**: `eldenring` running, or any `unseamless_launcher` running: throw
   `...: close it first; nothing was built or published`.
2. (new) `$serial` = `[long]` of `dist\last-serial.txt` (0 when missing) + 1.
3. (changed) **Build**: set `$env:UNSEAMLESS_RELEASE_SERIAL = "$serial"`, run
   `cargo build --offline --release`, and remove the variable in a `finally`
   (`Remove-Item Env:UNSEAMLESS_RELEASE_SERIAL`), so the tests and everything after run without
   it.
4. Tests, game addresses: unchanged.
5. **Sign** (`pack`): unchanged call. Afterwards `last-serial.txt` must read `$serial`, else
   throw.
6. (new) **Save `run\`**: for every manifest file and for `unseamless-coop\update-state.toml`,
   copy the current file from `run\` to `%TEMP%\unseamless-run-backup-<serial>\` (the folder is
   deleted first if it exists) and note its SHA-256, or note "absent". (Binaries, the notices and
   the state file only: no config, no log channel file.) `<old label>` in the lines below is the
   `label = "..."` value of the saved state file, or `no earlier build` when it was absent.
7. (new) Everything from here to the confirmed push runs in one `try`:
   a. guards again; then, from the repo root,
      `stage-run.ps1 -From dist\release-<serial> -Manifest dist\release-<serial>\update.toml -Label "build <serial>"`.
   b. the updates work folder as today (`Push-Location`), with two additions before
      `git add -A`: write `.gitattributes` with the single line `* -text`, and copy the release
      folder with `-Recurse`.
   c. after the commit, before the push: for every manifest file,
      `git rev-parse "HEAD:<name>"` must equal `git hash-object --no-filters -- <release file>`;
      also for `update.toml` and `update.toml.sig`. A difference: throw
      `<name> would be served with other bytes than the signed ones`.
   d. the push (`Run 'the push' { ... }`, which throws on a non-zero exit code). It is the last
      statement of the `try`.
   `catch` (the push not confirmed): **put back**, then rethrow. Put back = for each saved
   name, compare the file now in `run\` with the noted SHA-256 (or "absent"); only where they
   differ, copy the saved file over it (or delete a file noted "absent"); then verify every name
   again. Nothing differed: yellow
   `run\ was not changed (still on <old label>); build <serial> was signed but NOT published`.
   Something was copied and all verify: yellow
   `run\ was put back on <old label> (verified); build <serial> was signed but NOT published`.
   A copy or a verification fails: red
   `run\ could NOT be put back: it holds build <serial>, which is not published. Close the game and publish again.`
   (the backup folder is then kept and its path printed).
   `finally`: `Pop-Location` if step b pushed it; leave the work folder detached and delete the
   temporary branch, both best effort inside their own `try { } catch { }` (a tidy-up error
   after a confirmed push must not reach the `catch` above).
   A build that was signed and not published keeps its number (`dist\last-serial.txt`,
   `dist\release-<serial>\`, `dist\friend-<serial>.zip` stay); the next publish takes the next
   number. Friends never see the skipped one.
8. (new) The push is confirmed. Hash `run\unseamless_coop.dll` again; a difference from the
   manifest is thrown as an error. Print
   `run\ is on build <serial> (dll sha256 <16 hex>, the published file). Starting the game now only skips the friend check below.`
   and remove the backup folder (nothing is put back from here on).
9. GitHub wait: unchanged, but the cache-lag branch prints the line of step 8 again before its
   `exit 0`.
10. (changed) **Friend check**:
    - `eldenring` running when the step starts: yellow
      `friend check not run: the game is running (a launcher will not update next to a running game)`,
      no error, continue with step 11.
    - The `--update-only` launcher run is started with `Start-Process -PassThru` (no `-Wait`)
      and waits at most 3 minutes (`WaitForExit(180000)`, then `Kill()`). The existing wait for
      a launcher that replaced itself follows as today.
    - Then look at `eldenring` again, before anything is judged. Running (the owner started the
      game meanwhile): the same yellow "not run" line, no problems are collected, the `--check`
      run is skipped. Not running and the 3 minutes ran out: the problem
      `the launcher did not finish updating within 3 minutes`.
    - Otherwise judge as today, but compare **every** `[[file]]` of the manifest: SHA-256 of
      the file in the check copy equals the manifest's (`<name> is not the published one`).
    - `finally`: stop any `unseamless_launcher` whose path is inside the check copy
      (`Stop-Process -Force`, best effort) before the copy is removed, so a message box cannot
      leave the co-op password behind in `%TEMP%`.
11. (new) Last lines: the line of step 8 once more, then the existing
    `Friends get build <serial> at their next launcher start.`

### E. Settings a release carries

#### E1. `crates/launcher/src/update.rs`

- Split out `pub fn merge_settings(config: &mut toml::Table, set: &toml::Table) -> Result<Vec<String>, String>`
  (the loop that is in `apply_settings` today, unchanged in behaviour); `apply_settings` calls
  it.
- Comments (module doc, `Settings::set`, `apply_settings`): each key of
  `[settings.set.<section>]` replaces that key of the section; a key that holds a table
  (`debug.probes`) replaces the whole table, so a friend's probes are exactly what the release
  lists.

#### E2. `crates/launcher/src/release.rs`

- `dist/friend-settings.toml` missing or unreadable is an error:
  `dist/friend-settings.toml is required (the settings every friend's config gets): <why>; nothing was written`.
  The header comment says "required, private".
- New `fn check_friend_config(base: &toml::Table, set: &toml::Table) -> Result<(), String>`,
  called with the parsed `--config` file (`toml::from_str::<toml::Table>` of the same file
  `group_password` reads; a parse error names the file) and `friend_settings.set`, at step 2 of
  the order in A5:
  1. `set.debug.probes` must be a table (without it the host's probes would be copied into a
     friend's config).
  2. `set.session` must not have a `password` key (plain settings are public and logged; a new
     password goes in `[secret] session_password`).
  3. Merge in memory (`update::merge_settings` on a clone of `base`). The result must have
     `debug.auto_session` equal to the string `join` and none of `drive_create`,
     `drive_fire_solo`, `fabricate_slot_array`, `force_netsession_ready`, `drive_add_peer`,
     `drive_establish_handler` reading `true` (`as_bool() == Some(true)`) under `debug.probes`;
     a missing key counts as false.
  Each failure names the key and ends in `nothing was written`. Today's
  `dist/friend-settings.toml` passes all three (it sets `auto_session = "join"` and carries a
  `[set.debug.probes]` table without any of the six set true).

### F. Docs (by the implementer, in the same change)

- `docs/PORT-2.7.2.0.md`, "The game library's licence": the notice is now carried
  (`THIRD-PARTY-NOTICES.txt`, built by `unseamless_release pack` from the pinned checkout, in
  every release and every friend folder; never committed). Add a dated line naming the first
  release that carries the file.
- `AGENTS.md`, fork notes: `publish.ps1` also stages `run\` on the published build and puts it
  back if the publish fails; `stage-run.ps1 -From/-Manifest/-Label`; the build id format
  `<sha7>[-dirty]-<src8>` and the `build:` log line.
- `README` text inside the friend zip: see C2.

### Order of things at run time

Init thread, once (`app::install` -> `init_subsystems`): `logger::init` -> `build_info::init`
(read our own file, hash it, the `build:` line) -> the rest as today. Nothing else reads `OURS`
before this (the first session is started by a game-thread feature much later).

Co-op driver thread, host waiting for a guest, one pass of `run_discovery` (every 250 ms):
`discovery.poll()` -> (`Role::Hosting`) `host_publish_build` (a write only while the first one
has not succeeded, at most one a second) -> `poll_host_members`.

Co-op driver thread, one pass of `run_session` (every 100 ms): ... pump -> `exchange_game_lobby`
(1 Hz) -> `exchange_build` (1 Hz: publish ours if not confirmed, read the partner's, log a
change) -> verdict if the reading changed (log, `build_info::report`, banner) ->
`update_link_status` -> handshake-timeout check. Before the first pass:
`forget_partner_build`.

Game thread, one frame (`module_ticks`): ... `coop_messages::tick` -> `build_info::tick` (nothing
unless a notice is pending and due; then at most one `coop_messages::show`) -> ...

Between the threads: `OURS` is written once before any reader. `NOTICE` is the only shared
state: the driver thread takes it with a blocking `lock` for a few field writes; the game thread
takes it with `try_lock` and gives the frame up when it is busy. `PENDING` is a relaxed atomic
hint. `LobbyDiscovery` and its new fields never leave the driver thread. The session generation
orders reports from an old driver that is still winding down against a newer one.

### Failure paths

| what fails | what happens |
|---|---|
| git missing at build time | id `nogit-<src8>`, no git re-run paths; build goes on |
| a build input cannot be read | `cargo:warning`, `src8 = nohash00`; build goes on |
| the DLL cannot read its own file | `dll_sha256=unknown`; `Same` then needs equal release and id |
| `SetLobbyData(usc_build)` answers false | written again once a second, while waiting for a guest and during the session; logged on the 1st and 10th failure and on success |
| our member data does not read back | re-written (10 times, then every 30 s), one warn line |
| the partner's token never arrives | `Older` only with the control key present for 5 readings, else `Unknown`: one log line, nothing on screen |
| a token that does not parse | `Differ`; text `A_SHORT` for a newer format, else `C_SHORT` |
| message functions moved (prologue) | `can_show()` false: one `build:` line, no call, no retry |
| the game's queue refuses | retry every 2 s, 30 times, then one "given up" line |
| not in gameplay | the tick waits; no try is counted |
| `build_warning` off | one `build:` line, no on-screen message; all `coop:` lines still written |
| a panic in the tick | caught; the feature firewall and `catch_unwind` as in the neighbours |
| `gameplay.solo_rules` off (co-op modules not installed) | `build_info::tick` is never called: nothing on screen; the `coop:` lines and `armed` are still written |
| the game is started between the sign step and staging | staging's guard throws before any copy; the put-back finds nothing changed, copies nothing, and says so |
| the game is started during the GitHub wait or the friend check | the friend check reports "not run"; no failure |
| the friend check's launcher hangs (a message box) | stopped after 3 minutes, reported as a problem, and stopped again before the check copy is removed |
| a package without a licence file that does not offer MIT | `pack` errors before writing anything |
| stamp missing or of another serial | `pack` errors before writing anything |
| a licence source missing | `pack` errors before writing anything |
| friend settings missing or unsafe | `pack` errors before writing anything |
| staging, blob check or push fails | `run\` put back and verified; nothing published |
| GitHub cache lags | as today, plus the `run\` line before the exit |
| the game runs when the friend check is due | check skipped with a yellow line |

## Live switches

| name | description text | default |
|---|---|---|
| `build_warning` | `a player whose partner runs another mod build is told on the game's message line who must restart the launcher (build_info.rs); the log lines are written either way` | on |

Appended at the end of `Live`, `LIVE_NAMES` and `LIVE_ON`; `LIVE_FILE_STAMP` bumped. It gates
only the on-screen message. Build identity, the lobby exchange, the verdict log lines, the
notices file and the publish changes are not behind a switch: they change no gameplay.

## Log lines

DLL log (`unseamless-coop\logs\unseamless_coop-*.log`):

```
build_id    = <sha7>[-dirty]-<8 hex>                                   (header, existing field)
build: USC-STAMP release=<N|dev> id=<sha7>[-dirty]-<8 hex>; dll_sha256=<16 hex|unknown> size=<bytes>
coop: published our build on our lobby (usc_build=1|<release>|<id>|<16 hex>, ok=<true|false>)
coop: published our build as member data (usc_build=<token>, read back after <n> write(s))
coop: our build does not read back from the lobby after 10 writes (usc_build)                  [WARN]
coop: read the partner's build (usc_build=<token>)
coop: the partner publishes no build (usc_build empty for 5 readings, <usc_rest|usc_ver> present): an older build
coop: the partner's build is unknown (no partner in the lobby, or its lobby data has not arrived)
coop: the partner's build is still unknown after 10 readings (no usc_build and no <usc_rest|usc_ver> from it)
coop: the partner's build reading changed 12 times in this session; it is not followed any further (usc_build)   [WARN]
coop: builds match (dll <16 hex>, <build N|dev build>; linked=<true|false>)
coop: BUILD MISMATCH - ours <token>, partner's <token|none (older build)> (linked=<true|false>); notice: <text>   [WARN]
coop: the handshake never completed and the builds differ - that is the likely cause (see BUILD MISMATCH above)   [WARN]
build: mismatch notice armed: <text>
build: mismatch notice not armed again (same text within 60 s)
build: mismatch notice cleared (the builds match now)
build: mismatch notice accepted by the game's message queue (showing <1|2> of 2): <text>
build: mismatch notice refused by the game's message queue (try <n> of 30)
build: mismatch notice given up after 30 refusals: <text>
build: mismatch notice not shown (build_warning is off): <text>
build: mismatch notice not shown (the game's message functions are not armed): <text>
coop_messages: shown: <text>                                           (existing; now only when queued)
coop_messages: refused by the game's message queue: <text>
        (with spec 01 landed, these two are its one line: coop_messages: shown (queued=<bool>): <text>)
solo_rules: the live switch file had older defaults; rewritten [defaults ...]   (existing)
```

Publish output (console):

```
notices: <n> components (<m> never built for this target, skipped)
Release build <N> (<sha7>[-dirty]-<8 hex>) (serial <N>) signed with the main key.
staged: run\ is on build <N> (dll sha256 <16 hex>, verified against update.toml). Nothing was started.
run\ is on build <N> (dll sha256 <16 hex>, the published file). Starting the game now only skips the friend check below.
run\ was not changed (still on <old label>); build <N> was signed but NOT published
run\ was put back on <old label> (verified); build <N> was signed but NOT published
run\ could NOT be put back: it holds build <N>, which is not published. Close the game and publish again.
friend check not run: the game is running (a launcher will not update next to a running game)
friend check passed: an install from friend-<M>.zip updated itself to build <N> and starts.   (existing)
```

Pack errors (each ends in `nothing was written`): the stamp, a missing licence source, the
friend settings, as quoted in "Changes".

Friend's `launcher.log` (existing lines, new content): `update: installed THIRD-PARTY-NOTICES.txt`,
`update: now on build <N> (<id>)` or `update: now on build <N>: <label>`,
`update: THIRD-PARTY-NOTICES.txt is already current` on later releases.

## Tests

`unseamless-core`, `build_check::tests`:
- `a_token_round_trips_and_malformed_ones_are_refused`
- `the_file_id_is_the_first_16_hex_of_sha256` (known answer: `abc` -> `ba7816bf8f01cfea`)
- `the_same_dll_is_the_same_build_whatever_else_differs`
- `an_unknown_dll_hash_falls_back_to_release_and_id`
- `different_dlls_differ_and_each_side_is_told_who_restarts`
- `a_newer_token_format_reads_as_our_build_being_older`
- `no_token_is_an_older_build_only_after_5_readings_with_the_control_key`
- `no_token_and_no_control_key_stays_unknown`
- `a_partner_who_leaves_and_returns_is_judged_again` (`observe`: token, no partner, new token)
- `every_notice_is_ascii_and_at_most_60_characters` (serials 1, 17/18, 99/100, 999/1000,
  18-digit, `dev` on either side and on both, `None`)
- `a_partner_token_is_cleaned_before_it_is_logged` (newline, 500 characters, non-ASCII)
- `a_refused_notice_is_retried_every_2_s_and_given_up_after_30_tries`
- `an_accepted_notice_is_shown_again_in_a_game_session_or_after_45_s`
- `the_same_text_is_not_armed_again_within_60_s`
- `a_match_clears_a_pending_notice` (and the same text can then be armed again at once)
- `a_different_text_replaces_a_pending_notice`
- `an_older_generation_cannot_touch_the_notice`

`launcher` (`update.rs` tests):
- `a_nested_settings_table_replaces_the_whole_table`: config with `debug.enabled`,
  `debug.probes.{drive_create = true, drive_fire_solo = true, snapshot_secs = 5}`; set
  `debug.{auto_session = "join", probes = {drive_join = true, snapshot_secs = 30}}`; `probes` is
  then exactly those two keys, `debug.enabled` stays, one note names `debug.probes`.

`unseamless-coop` (`build_info.rs` tests):
- `the_stamp_has_the_form_the_release_tool_reads`: `STAMP` starts with `USC-STAMP release=`,
  contains ` id=` once, ends with `;`, is ASCII and at most 98 bytes (18 + the 80 `stamp_of`
  reads).

`unseamless_release` (`release.rs` tests, new module):
- `the_stamp_is_read_out_of_a_binary` (bytes before and after it; release `18` and `dev`)
- `a_binary_without_a_stamp_has_none` (also: the prefix with no `;` within 80 bytes)
- `the_label_always_names_the_build_number` (`label_for` with and without a text)
- `the_friend_config_check_passes_join_settings_with_a_probes_table`
- `the_friend_config_check_refuses_settings_without_a_probes_table`
- `the_friend_config_check_refuses_a_host_probe`
- `the_friend_config_check_refuses_auto_session_host`
- `the_friend_config_check_refuses_a_plain_password`

`unseamless_release` (`notices.rs` tests, on small made-up folders in the temp directory):
- `the_closure_follows_lock_dependencies_with_and_without_versions`
- `only_licence_named_files_are_taken_and_never_rs_files`
- `texts_come_out_lf_only_without_a_bom`
- `identical_texts_are_printed_once_with_every_component`
- `a_package_missing_from_the_cache_is_an_error_unless_it_is_never_built_here`
- `a_package_without_a_licence_file_must_offer_mit`
- `a_git_package_takes_the_licence_files_of_the_checkout_named_by_the_lock` (two repository
  folders holding a `<dir>` with the same commit prefix: only the one named by the URL is used)
- `the_same_input_gives_the_same_bytes`

`unseamless-coop`: `live_default_tests::only_the_switches_that_say_they_start_off_are_off` keeps
passing unchanged.

All of these are automated checks, not gameplay.

## One-run proof

What the owner does, once:

1. The friend starts their game **before** the publish and stays in it (they are on build 17).
2. The owner closes the game and double-clicks "Publish build".
3. The owner starts `run\unseamless_launcher.exe`; the friend presses the connect key.
4. After the message appears on the owner's screen (the friend's build 17 cannot show one),
   the friend closes the game, starts the launcher again (it updates), loads in and presses the
   connect key again. Play a minute, then both quit.

What settles each point:

| point | proved by | disproved by |
|---|---|---|
| the stamp survives the release build | publish prints `Release build 18 (<id>) (serial 18) signed` | pack error `stamped release=none` or `release=dev` |
| a build-script re-run recompiles the crate | `Compiling unseamless-coop` in the publish build output | its absence together with a stamp error |
| the notices file is built and complete | `notices: <n> components (9 never built for this target, skipped)` | any `nothing was written` error |
| line endings cannot break an update | publish passes the blob comparison; friend's `launcher.log`: `update: installed THIRD-PARTY-NOTICES.txt` | `<name> would be served with other bytes`, or `update FAILED: THIRD-PARTY-NOTICES.txt does not match the signed release description` |
| an old launcher installs a new file | `friend check passed` with every manifest file compared | `FRIEND CHECK FAILED` |
| `run\` is on the published build | host log `build: USC-STAMP release=18 ...; dll_sha256=<16 hex>` equal to the first 16 hex of the DLL's `sha256` in `dist\release-18\update.toml`, and the `run\ is on build 18` line | another hash, or `release=dev` |
| the id follows the sources | header `build_id = <sha7>[-dirty]-<8 hex>`; after any later source edit and build the last 8 hex differ | the same 8 hex after an edit |
| an older partner is detected without a timer (C4) | host log, first join: `coop: the partner publishes no build (usc_build empty for 5 readings, usc_rest present): an older build`, then `coop: BUILD MISMATCH - ours 1\|18\|..., partner's none (older build)` | `the partner's build is still unknown after 10 readings` (the control key did not arrive) |
| the notice reaches the game's queue (C3) | host log `build: mismatch notice accepted by the game's message queue (showing 1 of 2): Friend's mod is out of date. Friend must restart launcher.`; the owner reads it on screen | only `refused` lines and `given up`, or `not armed` |
| a returning partner is judged again (C2) | host log, second join: `coop: read the partner's build (usc_build=1\|18\|...)`, `coop: builds match (dll <16 hex>, build 18; ...)`, `build: mismatch notice cleared (the builds match now)` when one was still pending | no `builds match` line after the second join |
| guest -> host delivery and the read-back | guest log `coop: published our build as member data (..., read back after 1 write(s))`; host log `coop: read the partner's build` | guest `does not read back`; host `an older build` while the guest's `build:` line says 18 |
| host -> guest delivery | host log `coop: published our build on our lobby (..., ok=true)`; guest log `coop: read the partner's build (usc_build=1\|18\|...)` and `coop: builds match` | guest `the partner publishes no build (... usc_ver present)` |
| no false alarm between equal builds | no `BUILD MISMATCH` line in either log of the second join while both `build:` lines show the same `dll_sha256` | a `BUILD MISMATCH ... none (older build)` line with equal `build:` lines |
| the switch arrived | `live-switches.txt` on both PCs: the new stamp in line 1 and a line `build_warning = on    # ...`; log `the live switch file had older defaults; rewritten` | the old stamp |
| the same notices file is not downloaded again | the release after this one, dependencies unchanged: `update: THIRD-PARTY-NOTICES.txt is already current` | `installed THIRD-PARTY-NOTICES.txt` again |

Two different published builds (the `A_LONG` / `B_LONG` texts with numbers) are seen the first
time a friend is one release behind after this one; the lines are the same with both tokens
printed.

## Not doing / still unknown

Not doing
- No change to wire `VERSION`, `Hello` or `PROTOCOL_VERSION`.
- No refusal to play on a mismatch: the players are told, the session is not blocked.
- No build identity for the launcher exe beyond its hash in the signed release description.
- `run\` still never updates itself (maximum serial); only publish and `stage-run.ps1` change it.
- `scripts/win/stage-run-p2.ps1` and the `dx12-harness` build script are left as they are.
- The "has joined" message of `coop_messages::tick` is not retried when the queue refuses it
  (the session-flow spec of this batch owns the player-facing session messages).
- A window closed in the few seconds between staging `run\` and the push leaves `run\` one build
  ahead with no put-back; the next publish repairs it, and a session in between says so through
  the mismatch notice.

Still unknown (each has its line in the proof table or is stated here)
- Whether a message the queue accepted is always drawn, and whether a 58-character line is drawn
  whole: the log can only say "accepted". The longest text seen live is 60 ASCII characters.
  Only the players' eyes settle it; that is why the notice is shown twice.
- How long Steam takes to deliver lobby member data to the host. The design does not depend on
  it: nothing is decided without the control key, and a late token replaces `Unknown`.
- Whether Steam returns the local user's own member data immediately on read-back (inferred yes).
  If not, the guest logs the read-back one tick later; if never, one warn line, and the host's
  own reading is the proof either way.
- The wire-version case (two builds that cannot link) cannot be produced without building a
  wire-bumped DLL. It rests on static reading (the exchange and the verdict run before and
  without the link) and on the unit tests; the `linked=false` field in the verdict lines shows
  it whenever the token arrives before the handshake.
- The put-back path of publish runs only when a publish fails after staging. It is plain file
  copies with a hash check; its three output lines are listed above.
- The host's publish retry runs only if `SetLobbyData` answers false, which no log has shown
  yet: `ok=true` in the first `published our build on our lobby` line is the normal case.
- The exact licence expression in the game library's own manifests: not opened (the
  project's working rule: the library's files are not read into a chat). Not needed: both licence texts of the checkout are
  always carried, and pack refuses when either title or the commit id is missing.
- How much longer a publish takes with the extra release recompile of the DLL crate: read off
  the first publish.

## Implementation notes

Added 2026-12-04, when the spec was implemented (built, NOT run in game, NOT published; PORT item 93).

- Numbers taken: Live arrays 99 -> 100 (specs 04, 01 and 02 had landed), `LIVE_FILE_STAMP`
  `[defaults 2026-12-04g]` (the next letter of the stamp in the tree, not `2026-12-05a`), PORT item 93.
- Spec 01 had landed first, so `coop_messages::show` was kept: it already returned the queue's answer and
  logs `coop_messages: shown (queued=<bool>): <text>`. Added: `can_show()` and `pub(crate) in_any_session()`.
  `can_show()` has no `ARMED` term (as "Landing next to spec 01" says); `show` and `can_show` share one
  private test, `cannot_show(base)`, so they cannot drift. A4's two log lines do not exist.
- No guard bytes were added or changed and no new address is used; `check-source.cjs` reports no failure.
- `build.rs`: a listed input file that does not exist counts as "cannot be read" (`nohash00` and a warning).
  The serial variable is trimmed before it is tested. Checked on this PC: a second release build compiles
  nothing; `UNSEAMLESS_RELEASE_SERIAL=999999` re-runs the script, recompiles the crate and the built DLL holds
  `USC-STAMP release=999999 id=...;` once; a plain build afterwards is back on `release=dev`.
- `build_check`: `Delivery::refused` with nothing pending answers `(0, false)`. A release string counts as a
  number only when it is all decimal digits. `Delivery` also implements `Default` (clippy).
- `build_info::tick`: the refusal that gives up logs only the "given up" line (not also "try 30 of 30"). The
  "not armed" line is a warning.
- `coop.rs`: the overlay banner `coop-build` is also cleared where a host goes back to waiting in a kept
  lobby (next to the `coop-version` clear there). A pending on-screen notice is not touched there.
- `notices.rs`:
  - a checkout folder must be named `<repository>-<hex digits>`, so `fromsoftware-rs-extras-...` is not
    taken for `fromsoftware-rs` (the spec's glob `<repository name>-*` would have matched it);
  - identical texts are printed once per section (the fixed entries each have their own section; the
    registry packages share one);
  - the MIT text is always printed at the end, also when no package lacks a licence file (the standard
    library's paragraph points at it); that paragraph says `Apache-2.0`, never the words the self-check
    looks for, so the check is met only by a real licence text;
  - the self-check asks for the two NON-AI titles always (C1 step 8; first implemented only for a git
    source whose repository is called `fromsoftware-rs`, fixed in review), and for the commit id of every git
    source; the section is titled "The game library" by its packages (`eldenring`, `fromsoftware-shared`),
    not by the repository's name, and the checkout folder is matched without regard to letter case (cargo
    names a GitHub repository's folder in lower case);
  - a section starts with a row of `#`, not `=`: MinHook's own licence text holds rows of `=`; a package
    whose manifest names no author (`iced-x86`) is listed with "none named in its manifest";
  - "components" counts the registry packages found, the git packages, and five fixed entries (this mod,
    MinHook, Dear ImGui, the menu font, the standard library). On this PC: 133 components, 9 skipped,
    317,624 bytes (the spec estimated about 291 KB for the texts alone).
- `release.rs`: `check_friend_config`'s messages name `dist/friend-settings.toml` and the key; a plain
  password's value is never repeated.
- `publish.ps1`: when the friend check's launcher runs out of its 3 minutes, that is the only problem
  reported (the file comparison and the `--check` run are skipped). The put-back rethrows the saved error
  (`throw $failure`). A `run\` whose DLL is no longer the published one after the push throws with the
  `stage-run.ps1` command that repairs it.
- `stage-run.ps1`: `-Label` is escaped for TOML; a manifest path that does not exist is an error.
- Not run: neither script (they are parse-checked with PowerShell's parser, and `Read-ManifestFiles` was
  run on made-up files), `unseamless_release pack`, the launcher, the game. `dist/friend-settings.toml` was
  not opened: that today's file passes `check_friend_config` is the spec's claim, settled by the first pack.
- Review fixes (2026-12-04, after three reviews; built and unit-tested, not run in game):
  - `build_check`: `ARM_GAP_MS` 10 s. A notice's first try starts a gap; a notice armed inside it (another
    text, or the same text after a "builds match") is first tried when the gap is over, and a text that
    replaces a waiting one takes over its moment. As specified, a partner that rewrote its token every second
    armed a fresh notice every second, each one a `show` that leaves its text with the game. `REARM_MS` and
    everything else of `Delivery` are unchanged. The test `a_match_clears_a_pending_notice` now says: armed
    again at once (no 60 s wait), first tried when the gap is over.
  - `build_check::count_change`, `CHANGES_MAX` 12: `judge_partner` follows at most 12 changes of the
    partner's reading per session (`forget_partner_build` starts the count again), then logs one warn line
    and leaves the reading as it is. This bounds the `coop:` and `build:` lines a partner's PC can cause.
    New log line: `coop: the partner's build reading changed 12 times in this session; it is not followed
    any further (usc_build)`.
  - `publish.ps1` `Stop-IfRunning`: a launcher without a game is waited for (90 s) before it counts as
    still open: it outlives its game while it sends the session's logs. Run on its own with a stand-in
    process of that name: no launcher, returns at once; gone after 6 s, returns after 6 s; still there
    after 90 s, throws.
  - `scripts/rig.sh package` reads the build id out of the built DLL's stamp (`dll_build_id`) instead of
    working it out again from git. Not run (it is upstream's bundle path); `bash -n` passes and the function
    was run on the local release DLL.
- Tests added beyond the list: `the_release_description_lists_files_the_way_the_scripts_read_them`
  (release.rs: the `update.toml` text keeps the line form the two scripts read),
  `the_real_tree_builds_its_notices` (notices.rs, ignored: this PC's cargo cache),
  `the_build_warning_switch_sits_at_its_own_name` (solo_rules.rs); from the review fixes:
  `texts_that_keep_changing_start_a_notice_at_most_every_10_s`,
  `a_reading_that_keeps_changing_is_followed_12_times` (build_check.rs),
  `the_game_library_keeps_its_two_titles_whatever_its_repository_is_called` (notices.rs).
- The dated line in docs/PORT-2.7.2.0.md names "the first release published from this change (build 18 if
  it is the next publish)": no release has been made with it yet.
- Second look (2026-12-05; neither script was run, both are parse-checked, and step 7 was run on its own
  against made-up folders with `git` and `stage-run.ps1` replaced by stand-ins):
  - `publish.ps1` step 7: the put-back of `run\` is in the `finally` block, done whenever the push was not
    confirmed (`$pushConfirmed`), with no `catch`. PowerShell runs no `catch` block for Ctrl+C: a run stopped
    between the staging and the push left `run\` on a build that is not published, without a word. A thrown
    failure is thrown on after the block as it is (no `throw $failure` any more); the two `NOT published`
    lines are unchanged. A put-back that breaks itself says `run\ could NOT be checked or put back (...)`. A
    closed window still runs nothing.
  - `dist\last-published.txt`: written by `publish.ps1` right after the confirmed push (best effort), and
    made once from `last-serial.txt` when it does not exist at the start of a publish (until now every
    signed build was also pushed). `stage-run.ps1`'s note about "another build than the last published
    release" reads it; `last-serial.txt` also counts a build that was signed but NOT published, and the
    note's command would have staged that build.
