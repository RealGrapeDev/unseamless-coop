# 03 - Steam IDs and the Windows user name in logs that leave the PC

Date: 2026-12-04. Game: ELDEN RING 2.7.2.0. All paths are relative to the repo root.
Nothing in this spec was built or run. Evidence is labelled **live** (counted in real session logs;
counts only, no id or name was copied), **static** (read in the code, the scripts, the built
binaries or a dependency's source) or **inferred**.

No game function is hooked or called by this work, so there is no address to byte-check. The only
game-memory reads it touches are three existing byte dumps, which may read up to 7 bytes more of
the same message, never past the message's own length.

## Goal

- No log that leaves a player's PC carries a raw Steam ID in any printed form (decimal, hex,
  byte dump), a Windows or Linux user folder name, a Steam persona name, the co-op password or the
  log channel link.
- A player is still one recognisable tag (`peer-k1a2b3c4d`) in every log of a session, the same tag
  on both PCs, and the tag cannot be turned back into the Steam ID without the co-op password.
- Log sending keeps working whatever the scrubber meets: a bad line costs that one line, never the
  upload, never the game, never the launcher.
- The shipped `unseamless_coop.dll` and `unseamless_launcher.exe` no longer contain the builder's
  Windows user name, and a release that would contain it is refused.
- The owner gets a tool that makes scrubbed copies of the logs already on disk.

## What is true today

Routes out of the PC
- static: `crates/unseamless-coop/src/logger.rs:174-178` tees every record, unchanged, into the run
  file (release: `ThreadedLog`, a writer thread; debug-assertions builds: `DurableLog`), the
  on-screen ring (`logbuf.rs`) and the forward queue (`forward.rs:131`).
- static: the forward queue is drained on the co-op driver thread (`coop.rs:846`), sent as
  `ModMessage::Log`, and stored on the host by `peer.rs:519` -> `LogBundle::add`
  (`unseamless-core/src/diagnostics.rs:204`) unchanged. Both staged configs have
  `forward_to_host = true`.
- static: `crates/launcher/src/standalone.rs` `Log::line` (line 601) appends unchanged text to
  `unseamless-coop/launcher.log`, which is never truncated. `crates/launcher/src/logsend.rs:64-93`
  zips the whole `launcher.log` plus `logs/*-<game pid>.log` byte for byte and posts them.
- static: `scrub_steam_ids` (`diagnostics.rs:675`) runs only on the host's forwarded files
  (`:284`) and on the overlay's export (`:784`). It knows 17 digits starting `76561` and
  `0x` + 15/16 hex digits. Nothing scrubs paths.

What the logs hold (live; 241 files, 931,965 lines, 2 distinct players)
- Decimal ids: 1,747 tokens. None follows a letter or `_`, none is a fraction.
- Byte dumps: 2,454 lines hold all eight id bytes little-endian (`xx xx xx xx 01 00 10 01`).
  2,449 are `net_trace.rs` head dumps of message type 0x36 in run logs, the id always at offset 0
  (of 3,047 type-0x36 lines; none at another offset); the other 5 are the same lines inside the
  host's forwarded files, which today's scrubber let through. No line has the constant half
  without four bytes before it. No line has the big-endian constant (`01 10 00 01`) followed by
  more bytes; 260 side-channel heads end with it.
- Old tags: 395,016 `peer-xxxxxxxx` tokens in 394,247 lines (42 % of all lines), at most 2 a line.
- User folders: 465 lines contain `<drive>:\Users\<name>\`; every one of the 889 occurrences is
  followed by a separator; the longest name is 5 bytes. The bare name never occurs outside such a
  path (0 of 386 lines). No UNC path, no `/home/`, no doubled backslash, no forward-slash form.
- Launcher logs (90 files, at most 882 lines): no user folder so far (the games sit outside the
  profile). At most 50 lines lie between the second-last `launcher start` line and the end.
- Longest line: 723 bytes. 50,211 lines contain non-ASCII text. Largest run log: 7.5 MB.
- The only `key =` shape with a secret-like key is the header's `password = "<redacted>"` (96
  lines). No webhook link, no 32-hex lobby token is logged (static: no statement prints one).
- static + live: `coop_messages.rs:171` logs the join announcement with the guest's Steam persona
  name (24 lines). Other shown messages carry character names.

The tag
- static: `peer_tag` (`diagnostics.rs:645`) is the low 32 bits of FNV-1a-64 over the id's
  little-endian bytes. Those bits depend only on the low 32 bits of the running state, and an
  individual id's upper four bytes are the constant `01 00 10 01`, so the last four steps run
  backwards and the first four fall to a meet-in-the-middle over 2 x 2 bytes. The designer's
  prototype returned 1.9 candidate account ids per tag in 27 ms. Today's tag only hides the id
  from a casual reader.
- static: an individual account's id is `value >> 32 == 0x0110_0001`; in decimal always 17
  digits. The current `76561` prefix test accepts about 233 times more values.

The writer
- static (simplelog 0.12.2, `loggers/logging.rs`, `writelog.rs`): one record reaches the writer as
  several `write` calls (time, level, each formatted piece; `{:#x}` writes `0x` and the digits
  separately), all under `WriteLogger`'s mutex, and ends with a newline. So `ThreadedLog::write`
  allocates and sends once per fragment, not per record as its comment says, and a scrub per
  `write` call could never see a whole token.
- static: `WriteLogger::log` does `lock().unwrap()`. A panic inside a `write` call would poison
  that mutex and make every later log call panic on the game thread.
- static: `logger.rs` `install_panic_hook` logs `PANIC: {info}` from any thread. `{info}` quotes
  the panic message, which for a string-slicing panic quotes the string.
- static: the release profile is `panic = "unwind"` for the whole workspace, so `catch_unwind`
  works in the DLL and the launcher. The launcher is a windows-subsystem exe with no panic hook
  and no `catch_unwind`; neither has `coop.rs`.

Keys and passwords
- static: the launcher opens its log (`standalone.rs:114`) before the self-update (`:151`), which
  can write a new co-op password into the config (`update.rs:290-299`); the DLL creates the config
  with a generated password on a first start (`unseamless-coop/src/config.rs:48-66`).
- static: `Config::password_is_valid` needs 8 characters; a shorter one stops the game, but only
  after `logger::init` (`app.rs` `init_subsystems`, then `pre_task_startup`).
- static: three places print a TOML parse error with `{e}`: `unseamless-coop/src/config.rs:43`,
  `launcher/src/update.rs:256` (the opened sealed settings) and `:265` (the friend's config).
  toml 0.8.23's `Display` prints the offending source line. Its `message()` alone is not safe
  either: serde's wrong-type message quotes the value (`invalid type: integer ...`), which for
  an unquoted all-digit password is the password.
- static: `update.rs:278/283` log `set <section>.<key> = <value>` for plain release settings.

The binaries
- static (byte scan of `run/unseamless_coop.dll` and the launcher, counts only): the DLL holds the
  builder's profile path 131 times as single-byte text and 8 times as UTF-16 (C++ assert file
  names of `imgui-sys`, compiled by `cl`, which rustc flags do not reach); the launcher 37 times.
  Every one of the 176 points into `<profile>\.cargo\registry\src\` (166) or
  `<profile>\.cargo\git\checkouts\` (10). The bare user name occurs nowhere else in either file.
  `strip = true` removes none of them.
- static: `release.rs` `cmd_pack` ships exactly these two binaries; `friend_readme` tells friends
  the logs "show your Steam ID and your Windows user name".
- static: `release.rs` `repo_root` takes the fourth ancestor of the tool's own path, so the tool
  only works from `target\<triple>\release\`.

Other
- static: `solo_rules.rs`: `enum Live` ends with `GuestWorldDrawing`; `LIVE_NAMES` and `LIVE_ON`
  have 90 entries; `LIVE_FILE_STAMP` is `"[defaults 2026-12-04c]"`; `live()` is one relaxed atomic
  load; a description must not contain the upper-case word `OFF` (test
  `only_the_switches_that_say_they_start_off_are_off`).
- static: with `own_id_steam` on, the game's own session id reads the Steam ID in a session, so
  `session_probe.rs:4585` ("base-data 0x08 sender id") can print the low 32 bits of it, which is
  the account id. All 51 live lines read 0 (offline). A bare 32-bit account id has no shape a
  scrubber could recognise.
- static: `LogBundle::forwarded_artifacts` re-renders and re-scrubs every retained record (up to
  50,000) each time the bundle changes, on the host's driver thread.
- measured (the designer's JavaScript prototype of the rules, 930,858 lines, 126 MB): 1.96
  microseconds per line; 5,295 lines changed, every one in a known family; afterwards no id form
  and no user folder shape remained. Peak in a live log: 441 lines inside one 16.7 ms slot.
- static: a diag report section is logged as `---- <title> ----` followed by `key = value` lines
  with the keys padded to the longest key of that section (`DiagnosticReport::render`,
  `diagnostics.rs:355`). Both staged configs have `[debug.probes] snapshot_secs = 30`, so the
  report is logged at boot and every 30 s.
- static: `crashdump.rs:273` calls `log::logger().flush()` from the crash filter. With the writer
  thread that call does nothing today (it does not wait for the queue).
- static: `net_trace.rs` `on_side_frame` (line 169) is handed the whole frame, not a head.
- static: five existing tests in `diagnostics.rs` (`forwarded_artifacts_are_per_peer_ordered_and_scrubbed`,
  `scrub_replaces_steam_ids_and_leaves_other_numbers`, `scrub_replaces_steam_id_shaped_hex_registers`,
  `export_bundle_has_all_sections_and_scrubs_ids`, `export_bundle_can_include_forwarded_log_summary`)
  write their test id as one 17-digit decimal literal that lies in the id range.

## Decisions

Each critic problem was checked against the code.

1. **A scrubber panic is contained only on the writer thread, and loops there. Real, accepted,
   with one part changed.**
   Verified: no `catch_unwind` in `coop.rs` or anywhere in `crates/launcher/src`; the panic hook
   logs from any thread; the prototype cuts the original line with indices taken from a
   lower-cased copy. Worse than the critic says for debug builds and the no-thread fallback: there
   the scrub runs inside `WriteLogger`'s mutex, so the hook's own `log::error!` would deadlock on
   it.
   - (a) accepted: the scrubber is byte-wise only (ASCII folding on the original bytes, output
     built by copying byte ranges, no `to_lowercase`, no index carried between two copies), with
     non-ASCII and random-input tests.
   - (b) accepted: containment lives in core (`scrub::contained_*`), and every sink calls only
     that.
   - (c) accepted: a thread-local "in scrub" flag; the DLL's panic hook returns at once when it is
     set; core counts the panics.
   - (d) rejected as written. Dropping every later line after three panics would blank the log,
     which is the owner's only evidence. With (b) and (c) there is no loop left to break: one
     panic costs exactly one line (`<line dropped by the privacy scrub: N bytes>`), nothing is
     logged about it, and the count shows in the diag section.

2. **The send gate fails closed for ever. Real, accepted.**
   `launcher.log` is append-only and always in the upload. The check now works per line and
   repairs: an objected line is replaced in the staged copy and the upload goes ahead. Only the
   current session's part of `launcher.log` is staged. The whole send is refused only when staging
   itself fails; no path sends an original file.

3. **Legacy mode: two mappings, not idempotent, irreversible in-place use. Real, accepted.**
   - One mapping everywhere: the new tag is keyed over the old tag's 32-bit value, so "raw id" and
     "its old tag" give the same new tag in every log, old or new. There is no legacy mode any
     more: every scrubber always rewrites old-shape tags.
   - New tags have their own shape (`peer-k` + 8 hex), so a second pass changes nothing.
   - The scrub tool never works in place and deletes nothing: it writes a new folder, renames
     files whose names carry a tag, and writes a private old-tag -> new-tag table beside it.
   - `fetch-logs.cjs` removes a downloaded raw zip only after the scrub succeeded.

4. **`--remap-path-prefix` does not reach the 8 UTF-16 strings. Real (re-counted: 8), accepted.**
   No compiler flag is used. The published binaries are built from a mirror of the cargo
   registry and git checkouts outside the user profile, so both rustc and `cl` see neutral paths
   (every one of today's 176 strings points into those two folders). The "does `--config` append
   or replace rustflags" unknown disappears. To avoid a full rebuild on every switch between a
   normal build and a publish build, the publish build gets its own target folder. The release
   gate sits in `cmd_pack` (the one place both shipped files pass), searches case-insensitively
   in UTF-8 and UTF-16LE for the `<drive>:\Users\` shape, the builder's profile path and the bare
   user name, and fails closed.

5. **The launcher keys once, too early, and core falls back to the reversible tag. Real,
   accepted.**
   - No sink ever emits an FNV tag. Core's tag key is either set by the DLL or a random
     per-process key.
   - The launcher has no process key. `Log::line` uses a scrubber that never prints a tag
     (`<steam-id>`). `logsend` derives the key from the password it reads at send time (after the
     update, after the game exited) and compares its fingerprint with the one in each run log's
     header; on a mismatch that file's leftovers are masked, never tagged with a second key.
   - A 4-hex key fingerprint (`kf=`) is printed in both headers and in the launcher's scrub line,
     so "different passwords" is visible at once.
   - The DLL uses a random key when the password is too short (the game stops a moment later
     anyway), so a weak password never keys a tag.
   - The tag cache is lock-free and cleared when the key is set.

6. **The password can be echoed by TOML parse errors. Real, accepted with two changes.**
   - All three parse sites (the critic lists two, the design one) print a value-free text: line,
     column and the first line of the message with every quoted or backticked part removed.
     `message()` alone is not enough (see "What is true today").
   - Rejected: the password itself as a scrubber literal. A chosen password that is a word found
     in ordinary lines (`eldenring` in `...\eldenring.exe`) would be shown to every reader by the
     replacement itself. Instead the scrubber has a value-free shape rule: after a key whose name
     ends in `password`, `passwd`, `webhook`, `token` or `secret` and an `=`, the rest of the line
     is redacted.
   - Accepted: the Discord webhook shape rule, and the 32-hex lobby token as a literal (random
     looking, so the replacement tells nothing). `update.rs:278/283` redact secret-named keys.

7. **Rule gaps and an unsafe reading of the dump helper. Real, accepted.**
   Big-endian byte dumps are masked too. The dump helper only ever looks at bytes the caller
   read; callers read `min(message length, shown + 7)`; the fixed 0x20-byte object dump gets no
   look-ahead. UNC and admin-share profile paths and Linux homes outside `/home` are covered.
   Separators are "one or more".

8. **Proof lines that pass or fail for the wrong reason. Real, accepted.**
   - Cost: an average and a count of slow lines, not a maximum.
   - Path lines: the design's source edits that print paths relative to the install are dropped
     (`logger.rs`, `config.rs`, `mods.rs`, `coop.rs`, `overlay.rs`, `flag_sync.rs`). The sink is
     the mechanism for paths, live-proven by the guest's own lines, so "path catches" are expected
     and only "id catches" must be zero. This also removes the statement the critic found missing.
   - Fetched logs are checked with the tool's own count mode (the same range test as the code).
   - The host's forwarded file states how many lines had to be rewritten on arrival.

Changes of my own, after re-checking the design's claims
- A line longer than 64 KiB is replaced by a placeholder, not cut: a cut could split an id over
  two pieces. Live maximum is 723 bytes.
- `LogBundle::forwarded_artifacts` no longer re-scrubs the whole bundle on every change; records
  are scrubbed once on arrival.
- `coop_messages::show` keeps its signature (nine callers); a second function takes the log text.
- The friend README's sentence about logs is corrected.
- Confirmed as designed: the id range test, the fraction guard (0 live cases either way), the
  writer mechanics, the save redirect line (text only, after the redirect is staged), 0x140A1D500
  returning 0 for an offline game (it loads the object held at `[rcx]` and, when there is one,
  hands over to that object's method at vtable slot +0x50).

Pre-implementation check (2026-12-04, against the working tree with its uncommitted changes)

Every file, function, static, constant, line number and count named in this spec was compared
with the working tree; all exist as stated (`solo_rules.rs`: 90 entries, last `GuestWorldDrawing`,
stamp `2026-12-04c`; `flag_sync.rs:1568`). The check changed these points, each already worked
into the sections below:

1. `set_tag_key` takes a `shared` flag, and `tag_key_fingerprint()` is the one place that decides
   between a fingerprint and `random`. Before, a too-short password gave `kf=random` in the run
   header but a 4-hex fingerprint of the random key in the forwarded-file header and the diag
   section.
2. `scrub_steam_ids` goes through `contained_text` like every other sink (it was the one caller
   of the bare scrubber, on the overlay's export thread).
3. The writer thread uses the same `ScrubWrite` as the inline writers. As written before, a line
   that passed the 1 MiB send limit was cut into pieces that were scrubbed one by one, so an id
   lying across the cut would have passed.
4. `ThreadedLog::flush` must not wait for the writer thread (the crash filter calls it).
5. S1 keeps an empty value (`password = ""` in the header says "no password set" and is no
   secret); `=` followed by `=` is no key. I1, the byte tokens of B1/B2, their byte order, what
   `Tags::Mask` inserts, an empty SEG and SEG without any space are now defined.
6. `toml_error` removes everything from the first to the last quote or backtick of the line.
   Removing "each quoted part" would have left the tail of a value that contains an escaped quote.
7. The side-channel head passes only its first 15 bytes to `hex_head` (the helper's contract is
   "at most `show + 7`"; the whole frame was passed).
8. `privacy.rs` logs its own start lines (`log_start`), counts the framer's over-long lines
   (`count_long`), cuts the remembered lines on a character boundary, and says so when its
   scrubber could not be stored.
9. `logsend`: an input that cannot be read is skipped and counted, a staging write that fails
   refuses the send; a key mismatch is only counted when the launcher has a key; the folders
   removed at the start are exactly `send-<digits>`.
10. The scrub tool: `--no-tag-map` (used by `fetch-logs.cjs`, which would otherwise leave a
    private tag map beside every fetched session), no tag map without a key, exit codes, the
    DLL's password rule (characters, not bytes). `fetch-logs.cjs` unpacks into its own `raw`
    folder and `--all` does not list `.incoming`.
11. `publish.ps1 -CargoHome` refuses a folder it did not create (the mirror deletes what the
    source does not have).
12. The diag section's real rendering (padded keys) is used in the log lines and the proof; proof
    points 7 and 11 say what can be read on which PC.
13. The export bundle's header carries the privacy line too.

## Changes

Source files use CRLF and are not rustfmt-clean: match the surrounding style. Line numbers are
those of the working tree on 2026-12-04; each change also names the text to look for.

### Where each step runs

| Step | Thread / process | Honours the live switch |
|---|---|---|
| A record is formatted and framed into whole lines (one channel send per record) | the logging thread (often the game thread) | no (no scrub here) |
| Run-log lines are scrubbed, timed, counted, written | `usc-log-writer` | yes |
| Debug-assertions builds, or no writer thread: the same, inline | the logging thread | yes |
| Forwarded lines are scrubbed before they are sent | guest's co-op driver thread | yes |
| Forwarded lines are scrubbed again on arrival | host's co-op driver thread | no (always) |
| Source statements print tags, masked dumps | wherever they log | no (always) |
| Launcher log lines are scrubbed | launcher process | no (always) |
| Staged copies are scrubbed, checked, zipped, sent | launcher process, after the game exited | no (always) |

The game thread does less than today: one allocation and one send per record instead of one per
fragment.

### A. Core (`crates/unseamless-core`)

#### A1. `src/crypto.rs`

- `const PEER_TAG_DOMAIN: &[u8] = b"unseamless-coop/peer-tag/v1\0";`
- `const PEER_TAG_FINGERPRINT_DOMAIN: &[u8] = b"unseamless-coop/peer-tag-fingerprint/v1\0";`
- `pub fn peer_tag_key(password: &str) -> [u8; 32]`: SHA-256(`PEER_TAG_DOMAIN` ‖ password bytes,
  verbatim, no trim or case fold).
- `pub fn key_fingerprint(key: &[u8; 32]) -> String`: lowercase hex of the first 2 bytes of
  SHA-256(`PEER_TAG_FINGERPRINT_DOMAIN` ‖ key). 4 characters.
- Module doc: three values are now derived from the password; all three domains differ.

#### A2. `src/diagnostics.rs`: the tag

- `pub fn fnv_low32(steam_id: u64) -> u32`: today's `peer_tag` arithmetic, returning the number.
- `pub fn tag_from_low32(key: &[u8; 32], low: u32) -> String`: `d` = SHA-256(key ‖
  `low.to_be_bytes()`); `format!("peer-k{:02x}{:02x}{:02x}{:02x}", d[0], d[1], d[2], d[3])`.
- `pub fn peer_tag_with(key: &[u8; 32], steam_id: u64) -> String` =
  `tag_from_low32(key, fnv_low32(steam_id))`.
- `static TAG_KEY: OnceLock<[u8; 32]>`, `static TAG_KEY_SHARED: AtomicBool` (false).
  - `pub fn set_tag_key(key: [u8; 32], shared: bool) -> bool`: `TAG_KEY.set(key)`; on success
    store `shared` into `TAG_KEY_SHARED`, store `u64::MAX` into every cache slot, return true. If
    a key was already there (`set` failed): change nothing and return whether the stored key
    equals `key`. `shared` is true only for a key derived from the co-op password (the key the
    other PC derives too); a random key is set with `shared = false`.
  - `pub(crate) fn tag_key() -> &'static [u8; 32]`: `TAG_KEY.get_or_init(process_random_key)`
    (`scrub.rs` uses it for `Tags::Global`).
  - `fn process_random_key() -> [u8; 32]`: SHA-256 over two
    `std::collections::hash_map::RandomState::new()` hashes of a constant, the process id and the
    system time in nanoseconds. Core has no other entropy source; `RandomState` is seeded by the
    OS per process.
  - `pub fn tag_key_fingerprint() -> String`: `crypto::key_fingerprint(tag_key())` when
    `TAG_KEY_SHARED`, else `"random"`. Every `kf=` this process prints comes from here (run
    header, start line, diag section, forwarded-file header), so they cannot disagree.
- `pub fn peer_tag(steam_id: u64) -> String` = `peer_tag_with(tag_key(), steam_id)` through a
  cache: `static TAG_CACHE: [AtomicU64; 8]`, all `u64::MAX`; slot = `low & 7`; an entry is
  `(low as u64) << 32 | tag_value`; a slot that is `u64::MAX` or holds another `low` is a miss
  (compute, store). No lock. The doc comment loses "FNV-1a; not a security primitive" and says:
  keyed with the session password, same tag on both PCs, old-shape tags map to the same value.
- Tests never call `set_tag_key` (process-global); they use `peer_tag_with` or compare
  `peer_tag(id)` with itself. The five existing tests that write their id as a decimal literal
  build it from a made-up account number instead, the way the new tests do (see "Tests").
- `RunInfo`: new field `pub privacy: String` (empty from `from_config`). `header_block` prints
  `privacy     = {privacy}` after the `session_id` line when it is not empty.
- `scrub_steam_ids(text)` becomes
  `crate::scrub::contained_text(crate::scrub::global(), text, &mut crate::scrub::Hits::default())`
  (contained like every other sink: `export_bundle*` calls it on the overlay's export thread);
  its doc comment describes the new rules. `scrub_hex_steam_ids`, `steam_id_tag`,
  `steam_hex_tag` are removed.

#### A3. `src/diagnostics.rs`: `LogBundle`

- New field `rewrites: Vec<(String, u64)>` (peer label, records changed on arrival; an entry is
  added the first time a label is seen and never removed, also when the 50,000-record cap drops
  that peer's old records).
- `add(&mut self, peer: impl Into<String>, mut record: LogRecord)`: before pushing,
  `let mut hits = Hits::default(); record.message = scrub::contained_text(scrub::global(),
  &record.message, &mut hits);` and when `hits.total() > 0`, add 1 to that peer's count. Only the
  message is scrubbed; the label is the caller's (`peer.rs:519` passes `peer_tag(from)`).
- `pub fn privacy_rewrites(&self) -> u64`: the sum.
- `forwarded_artifacts`: the header gains one line and the whole-contents `scrub_steam_ids` call
  is removed (run id and peer label are safe, messages were scrubbed in `add`):

  ```text
  ==== unseamless-coop forwarded log ====
  run_id  = <run id>
  peer    = <peer label>
  records = <n>
  privacy = keyed-1 kf=<fingerprint>, rewrites on arrival = <that peer's count>
  ==== begin forwarded log ====
  ```

  `<fingerprint>` is `tag_key_fingerprint()`. The record lines below the header are built as
  today (`[{seq:>5}] {level:<5} {message}`, continuation lines indented).

#### A4. New `src/scrub.rs` (`pub mod scrub;` in `lib.rs`)

Types and constants

```rust
pub const MAX_LINE: usize = 64 * 1024;
pub enum Tags { Global, Key([u8; 32]), Mask }      // Global = diagnostics::peer_tag's key
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hits { pub dec: u32, pub hex: u32, pub bytes: u32, pub old_tags: u32, pub paths: u32, pub secrets: u32 }
impl Hits { pub fn ids(&self) -> u32 /* dec+hex+bytes */; pub fn total(&self) -> u32; pub fn add(&mut self, other: &Hits); }
pub struct Scrubber {
    paths: Vec<(Vec<u8>, &'static str)>,     // normalised literal, replacement; longest first
    secrets: Vec<(Vec<u8>, &'static str)>,   // literal as given, replacement
    tags: Tags,
    #[cfg(test)] panic_on: Option<&'static [u8]>,   // a line containing this panics (containment test)
}
pub fn is_steam_id(value: u64) -> bool { value >> 32 == 0x0110_0001 }
```

Building

- `Scrubber::shapes(tags)`: no literals.
- `Scrubber::with_env_values(tags, &[(&str, &str)])`: one literal per (replacement, value). A value
  is used when, after trimming trailing separators, it has at least 6 bytes, contains a separator
  and is not a bare drive root. Stored ASCII-lower-cased, `/` as `\`, separator runs collapsed
  to one; duplicates dropped; sorted longest first.
- `Scrubber::from_env(tags)`: `with_env_values` over `APPDATA` -> `%APPDATA%`, `LOCALAPPDATA` ->
  `%LOCALAPPDATA%`, `USERPROFILE` -> `%USERPROFILE%`, `HOMEDRIVE` + `HOMEPATH` -> `%USERPROFILE%`.
  Each is read with `std::env::var(name).ok()`; a variable that is missing or not Unicode is
  left out (the shape rules P2 and P3 still apply).
- `add_secret_literal(&mut self, value: &str, replacement: &'static str)`: for the lobby token.
- `literal_count(&self) -> usize`: the path literals.
- `pub fn global() -> &'static Scrubber`: `OnceLock`, `shapes(Tags::Global)`.

Scrubbing

- `pub fn line_bytes(&self, line: &[u8], out: &mut Vec<u8>, hits: &mut Hits)`: `line` is one line
  without its terminator; the result is appended to `out`.
- `pub fn line<'a>(&self, line: &'a str, hits: &mut Hits) -> Cow<'a, str>`: borrowed when nothing
  changed; otherwise the bytes of `line_bytes` as a `String` (lossy conversion as the fallback:
  it must not be able to panic).
- `pub fn text(&self, text: &str, hits: &mut Hits) -> String`: line by line at `\n`, a trailing
  `\r` is kept outside the scrub.

The rules. Everything is done on bytes; every token the rules look for is ASCII, every other byte
is copied; every cut therefore falls on a character boundary. "id" means `is_steam_id`. `TAG` is
the new tag of the id (`Tags::Global`: `peer_tag`; `Tags::Key(k)`: `peer_tag_with(k, id)`;
`Tags::Mask`: the fixed text `<steam-id>`). "Word" means a maximal run of `[0-9A-Za-z]` (`_` ends
a word). "Sep" means one or more of `\` and `/`. The passes run in this order, each over the
previous pass's output; a pass whose trigger bytes are absent may be skipped as long as the
result is the same.

| Rule | Matches | Becomes |
|---|---|---|
| S1 key | an identifier (a maximal run of `[A-Za-z0-9_]`) whose ASCII-lower-cased form ends in `password`, `passwd`, `webhook`, `token` or `secret`, then zero or more spaces or tabs, then one `=` that is not followed by a second `=`. Only the first such key on a line is looked at; it is exempt when the rest of the line, trimmed, is empty, `""`, `''`, `<redacted>` or `"<redacted>"` | everything after that `=` becomes one space and `<redacted>` |
| S2 webhook | `/api/webhooks/` (ASCII case-insensitive) followed by digits, `/` and a run of `[A-Za-z0-9_-]` | that tail becomes `<redacted>` |
| S3 secret literal | a secret literal not touching a hex digit on either side | its replacement (`<lobby-token>`) |
| P1 env literal | a path literal, ASCII case-insensitive, `/` equal to `\`, each separator in the literal matching Sep in the text, followed by line end, a separator, whitespace, `"`, `'`, `)`, `]`, `,` or `;` | `%APPDATA%` etc. |
| P2 Users | `<letter>:` Sep `Users` Sep SEG, or `\\` HOST `\` SHARE `\Users\` SEG, or `\\` HOST `\Users\` SEG (`Users` ASCII case-insensitive; HOST and SHARE are runs without separators or spaces) | SEG becomes `<user>` |
| P3 home | at the start of the line or after whitespace, `"`, `'`, `=`, `(` or `<letter>:` : Sep, then `home`, `var` Sep `home`, `run` Sep `media`, or `media`, then Sep SEG | SEG becomes `<user>` |
| I1 decimal | a maximal run of ASCII digits that is exactly 17 long and an id, unless the two bytes before it are a digit and `.` (a fraction). Letters or `_` may touch the run on either side | `TAG` |
| I2 hex with prefix | a word that is `0x` or `0X` plus 15 or 16 hex digits and is an id | `TAG` |
| I3 bare hex | a word of 15 or 16 hex digits that is an id | `TAG` |
| B1 bytes, little-endian | in a list of two-hex-digit words joined by exactly one of ` ` or `, `: four tokens `01 00 10 01` | the up to four tokens before them become `..`; when there were four, ` <TAG>` is inserted after the `01` |
| B2 bytes, big-endian | in such a list: four tokens `01 10 00 01` followed by at least one token | the up to four tokens after them become `..`; when there were four, ` <TAG>` is inserted after the last |
| T1 old tag | `peer-` plus exactly 8 of `[0-9a-f]`, not followed by `[0-9A-Za-z]` | `tag_from_low32(key, value)`; with `Tags::Mask`: `<steam-id>` |

- SEG ends at the first of `\ / " < > | : * ?`, a control byte or the line end. If that is more
  than 64 bytes away, SEG ends at the first space instead (it is prose, not a folder name), or
  after 64 bytes when there is no space either. An empty SEG is no match; an already masked
  `<user>` ends at its own `<`, so it is empty and stays. SEG is kept when it is (ASCII
  case-insensitive) `Public`, `Default`, `Default User` or `All Users`.
- In P2's two UNC forms the leading `\\` is two or more backslashes and every later `\` is Sep.
  `\\?\C:\Users\...` is caught by the drive form.
- P3's folder words (`home`, `var`, `run`, `media`) are matched in lower case only.
- B1 and B2: a token is a word of exactly two hex digits (either case). A list is a run of
  tokens in which each token is followed by exactly one space, or by a comma and one space, and
  then the next token (`{:02x}` joined by spaces, and `{:02x?}` of a slice, are the two forms in
  the code). With `t[0..4]` the four constant tokens, B1's id is
  `0x0110_0001 << 32 | t[-1] << 24 | t[-2] << 16 | t[-3] << 8 | t[-4]` and B2's is
  `0x0110_0001 << 32 | t[4] << 24 | t[5] << 16 | t[6] << 8 | t[7]`. The inserted text is one
  space, `<`, the tag, `>` with `Tags::Global` and `Tags::Key`; with `Tags::Mask` nothing is
  inserted (the `..` already say it).
- B1 and B2 locate every constant on the unmodified token list first and apply the masks
  afterwards (a masked `..` is not a token). A constant with no token to mask changes nothing and
  counts nothing.
- Counting: S1-S3 -> `secrets`; P1-P3 -> `paths`; I1 -> `dec`; I2, I3 -> `hex`; B1, B2 -> `bytes`;
  T1 -> `old_tags`. Only a rule that changed the line counts.
- The scrubber's own code matches the profile shape piece by piece and must not contain the
  literal text `:\Users\`: the release gate (D1) searches the shipped files for it.
- The scrubber is idempotent: none of its outputs (`peer-k...`, `<steam-id>`, `<user>`, `..`,
  `%APPDATA%`, `<redacted>`) matches a rule.

Containment

- `thread_local! { static IN_SCRUB: Cell<bool> }`; `pub fn in_scrub() -> bool` (uses `try_with`,
  false when the thread-local is gone); `static SCRUB_PANICS: AtomicU32`;
  `pub fn scrub_panics() -> u32`.
- `pub fn contained_line_bytes(s: &Scrubber, line: &[u8], out: &mut Vec<u8>, hits: &mut Hits) -> bool`:
  remember `out.len()` and the flag's previous value, set the flag, run `s.line_bytes` inside
  `catch_unwind(AssertUnwindSafe(..))`, restore the flag. On a panic: truncate `out` to the
  remembered length, append `<line dropped by the privacy scrub: N bytes>` (N = `line.len()`),
  add 1 to `SCRUB_PANICS`, return false. A line longer than `MAX_LINE` is not scrubbed at all:
  append `<line over 65536 bytes dropped by the privacy scrub>` and return true.
- `pub fn contained_text(s: &Scrubber, text: &str, hits: &mut Hits) -> String`: the same per line.
- Every sink below calls only these two. Nothing in `scrub.rs` logs.

The independent check (used by the launcher and the release tool, written without the scrubber's
helpers except `is_steam_id`)

- `pub fn objection(line: &[u8]) -> Option<&'static str>` returns the first that applies:
  - `"id-digits"`: any maximal digit run of 17 digits that is an id (no fraction guard);
  - `"id-hex"`: any maximal hex-digit run of 15 or 16 digits that is an id;
  - `"id-bytes"`: `01 00 10 01` or `01, 00, 10, 01` directly preceded by a two-hex-digit token and
    the same separator, or `01 10 00 01` / `01, 10, 00, 01` directly followed by the separator and
    a two-hex-digit token;
  - `"old-tag"`: the T1 shape;
  - `"user-folder"`: a separator, `users` (ASCII case-insensitive), Sep, then a segment (cut
    like SEG) that is neither empty nor a kept name; or the P3 shape with a segment that is not
    empty.
- It is deliberately broader than the scrubber (no drive needed before `Users`, no fraction
  guard). A disagreement costs the one line it objects to.

Lines and files

- `pub struct LineFramer { pending: Vec<u8>, skipping: bool }` with
  `pub fn push(&mut self, fragment: &[u8], emit: &mut dyn FnMut(Framed))` and
  `pub fn finish(&mut self, emit: &mut dyn FnMut(Framed))`;
  `pub enum Framed<'a> { Line(&'a [u8], &'a [u8]) /* text, terminator: "\n", "\r\n" or "" */, TooLong }`.
  `push` appends, emits every complete line, and when `pending` passes `MAX_LINE` without a
  newline emits `TooLong` once, clears, and skips input up to and including the next newline.
- `pub struct FileStats { pub lines: u64, pub changed: u64, pub withheld: u64, pub too_long: u64, pub panics: u64, pub hits: Hits }`
- `pub fn copy_scrubbed(s: &Scrubber, input: &mut dyn BufRead, out: &mut dyn Write, check: bool) -> io::Result<FileStats>`:
  for each line (`read_until(b'\n')`): `contained_line_bytes`; when `check` and `objection` of
  the result is `Some(rule)`, write `<line N withheld by the privacy check: RULE>` instead (N =
  1-based line number) and count it; the terminator is written back as read.

Dump helper

- `pub fn hex_head(read: &[u8], show: usize) -> String`: `read` is what the caller actually read
  (at most `show + 7` bytes); the result prints the first `min(show, read.len())` bytes as
  two-hex-digit tokens joined by one space. For every little-endian id found anywhere in `read`
  (constant quad at `o+4..o+8`, also with `o` negative down to -3) the account bytes that fall
  inside the shown window are printed as `..`; for every big-endian constant quad the up to four
  bytes after it likewise. After the last shown byte of each id of which at least one byte was
  masked and whose eight bytes all lie inside `read`, ` <TAG>` (`Tags::Global`) is inserted.
  The helper never reads anything but the slice.

Small helpers

- `pub fn toml_error(e: &toml::de::Error, source: &str) -> String`:
  `line L column C: KIND`. L and C are 1-based and counted in `source` up to `e.span()`'s start
  (C in characters); without a span, or with a start beyond `source`, the result is KIND alone.
  KIND = the first line of `e.message()`; when it holds a backtick or a double quote, everything
  from the first of them to the last of them (of either kind) becomes `...`; then cut to 120
  characters (`chars().take(120)`). First-to-last, not pair by pair: serde prints a string value
  with its quotes escaped, and a pair-wise cut would leave the value's tail.
- `pub fn secret_key_name(name: &str) -> bool`: the S1 name test, for `update.rs`.

### B. The DLL (`crates/unseamless-coop`)

#### B1. New `src/privacy.rs` (`mod privacy;` in `lib.rs`)

```rust
pub fn init(config: &Config)            // first call in logger::init
pub fn kf() -> String                   // "1a2b" or "random"
pub fn header_value() -> String         // "keyed-1 kf=1a2b, user folders masked"
pub fn log_start(inline: bool)          // the "Run log, at start" lines; called by logger::init
pub fn text(text: &str) -> String       // source statements: always on, contained, env literals + shapes
pub fn path(text: &str) -> String       // = text
pub fn word(value: u64) -> String       // id -> peer_tag(value), else format!("{value:#x}")
pub fn sink_line(line: &[u8], out: &mut Vec<u8>)   // the file sinks: scrub + count + time
pub fn count_raw(lines: u64)                       // the file sinks, switch off: adds to LINES and RAW_LINES
pub fn count_long()                                // the file sinks, a framer TooLong: adds 1 to LINES and LONG_LINES
pub fn forward_text(message: String) -> String     // the forward sink
pub fn fields() -> Vec<(&'static str, String)>     // the diag section
```

- `static SCRUB: OnceLock<Scrubber>`; `fn scrubber()` = `get_or_init(|| Scrubber::from_env(Tags::Global))`,
  so a call before `init` still scrubs.
- `init` (a second call returns at once: `static INIT: AtomicBool`, `swap(true)`):
  1. key: `let shared = config.password_is_valid();` then
     `crypto::peer_tag_key(&config.session.password)` when `shared`, else
     `crate::config::random_key()` (new `pub(crate) fn random_key() -> [u8; 32]` in `config.rs`,
     from the existing `random_bytes`).
  2. `let set = diagnostics::set_tag_key(key, shared);`
  3. build the scrubber: `from_env(Tags::Global)`, and when `shared`
     `add_secret_literal(&crypto::lobby_discovery_token(&config.session.password), "<lobby-token>")`;
     `let stored = SCRUB.set(scrubber).is_ok();`
  4. remember for `log_start` (statics: three `AtomicBool`, one `AtomicUsize`): `shared`, `set`,
     `stored`, and `scrubber().literal_count()` (of the scrubber that is in `SCRUB` now).
  Nothing here logs (the logger is not up yet) and nothing here can fail: every step has a value
  to fall back on.
- `kf()`: `diagnostics::tag_key_fingerprint()`. It is 4 hex digits exactly when the key came from
  the password and was set before any tag was made; else `random`.
- `header_value`: `format!("keyed-1 kf={}, user folders masked", kf())`.
- `log_start(inline)`, in this order (texts in "Log lines"): the `log privacy: on ...` line
  (info; it says `off` when `live_log_privacy()` is off at that moment); when `!shared` the
  too-short warning; when `shared && !set` the made-before-start-up warning; when `!stored` the
  scrubber warning; when `inline` the logging-thread line (info).
- Counters (all `AtomicU64`, updated only by `sink_line`, `count_raw` and `count_long`): `LINES`, `RAW_LINES` (switch off),
  `ID_LINES`, `PATH_LINES`, `SECRET_LINES`, `OLD_TAG_LINES`, `LONG_LINES`, `NS_TOTAL`,
  `SLOW_LINES` (a line that took more than 1,000,000 ns). `static FIRST: Mutex<Vec<String>>`: the
  first 8 lines with an id hit, as scrubbed, cut to 100 characters
  (`String::from_utf8_lossy(..).chars().take(100).collect()`, never a byte slice; `try_lock`,
  skipped when busy or poisoned). `fields()` reads it with
  `lock().unwrap_or_else(|p| p.into_inner())`.
- `sink_line`: appends to `out` (the caller clears it). Add 1 to `LINES`; a line longer than
  `scrub::MAX_LINE` adds 1 to `LONG_LINES` (cannot happen behind the framer, which reports such
  a line as `TooLong` -> `count_long()`; kept for a direct caller); with a fresh
  `Hits::default()`, time `scrub::contained_line_bytes(scrubber(), line, out, &mut hits)` with
  `Instant` and add the nanoseconds to `NS_TOTAL`; add 1 to each `*_LINES` counter whose hit
  count is above 0 (`ID_LINES` for `hits.ids()`); remember the line in `FIRST` on an id hit. It
  never logs.
- `forward_text`: when `solo_rules::live_log_privacy()` is on, `scrub::contained_text(scrubber(), ..)`;
  else the message unchanged.
- `fields()`: `switch` (`on`/`off`), `key` (`format!("kf={}", kf())`), `lines`, `raw_lines`, `id_catch_lines`,
  `first_id_catches` (`(none)` or the list joined with ` | `), `path_catch_lines`,
  `secret_catch_lines`, `old_tag_lines`, `dropped_long_lines`, `scrub_panics`
  (`scrub::scrub_panics()`), `scrub_avg_ns` (`NS_TOTAL / max(LINES - RAW_LINES, 1)`), `slow_lines`.
- Doc comment rule for future code: a statement that prints a player id uses `peer_tag`,
  `privacy::word` or `scrub::hex_head`; a 32-bit account id has no shape the sink could catch.

#### B2. `src/logger.rs`

- `init`: call `crate::privacy::init(config)` first. After `RunInfo::from_config(..)`:
  `info.privacy = crate::privacy::header_value();` (make `info` mutable). The header is written
  as `crate::privacy::text(&info.header_block())`.
- `ThreadedLog::Thread` becomes `Thread { tx: Sender<Vec<u8>>, line: Vec<u8> }`.
  - `write`: append `buf` to `line`; when `line` ends with `\n` or is longer than 1 MiB, send
    `std::mem::replace(&mut self.line, Vec::with_capacity(256))`. Return `Ok(buf.len())`. This is
    safe under `WriteLogger`'s mutex, which is held for the whole record. No scrub here.
  - `flush`: send a non-empty `line`, nothing else. It must not wait for the writer thread:
    `crashdump.rs:273` calls it from the crash filter (today it does nothing there, and what is
    still queued when the process dies is lost, as today).
- New `struct ScrubWrite<W: Write> { inner: W, framer: scrub::LineFramer, buf: Vec<u8> }` with
  `fn new(inner: W) -> Self` and `Write`. It is the one place a run-log line is scrubbed; all
  three writers below are built on it.
  - `write(fragment)`: take the fields apart first (`let Self { inner, framer, buf } = self;`,
    so the closure can use `inner` and `buf` while `framer` is borrowed) and push the fragment
    through the framer. For each `Framed::Line(text, terminator)`: `buf.clear()`; when
    `crate::solo_rules::live_log_privacy()` is on, `privacy::sink_line(text, buf)`, else
    `buf.extend_from_slice(text)` and `privacy::count_raw(1)`; then
    `buf.extend_from_slice(terminator)` and one `inner.write_all(buf)`, its error dropped. For
    `Framed::TooLong`: `privacy::count_long()` and write
    `<line over 65536 bytes dropped by the privacy scrub>` plus `\n`. Always returns
    `Ok(fragment.len())`.
  - `flush`: `framer.finish(..)` through the same per-line code, then `inner.flush()`. A partial
    line can only be pending inside a record, and simplelog calls `flush` only between records
    (under the same mutex), so this never cuts a line in two.
- The writer thread owns `ScrubWrite::new(BufWriter::with_capacity(64 * 1024, file))` where it
  owns the bare `BufWriter` today; its loop stays as it is (`write_all` of every queued chunk,
  `flush` when the queue runs dry). Every chunk ends with a newline, except the pieces of a line
  that passed 1 MiB: for those the framer has already answered `TooLong` at 64 KiB and skips to
  that line's end across chunks, so no piece of an over-long line is scrubbed or written on its
  own.
- `ThreadedLog::Direct(File)` becomes `Direct(ScrubWrite<File>)`: `start` wraps the file it
  falls back on in both arms (`ScrubWrite::new(file)` when the clone failed,
  `ScrubWrite::new(direct)` when the thread did not start). The `Write` arms for `Direct` keep
  calling `write` and `flush` on it.
- Debug-assertions builds: `let file_writer = ScrubWrite::new(DurableLog(file));` (one fsync per
  line instead of one per fragment).
- `let inline = cfg!(debug_assertions)` or, in a release build,
  `matches!(file_writer, ThreadedLog::Direct(_))`, taken before `file_writer` moves into
  `WriteLogger::new`.
- `install_panic_hook`: the closure's first statement is
  `if unseamless_core::scrub::in_scrub() { return; }`.
- After `CombinedLogger::init` succeeded, before the existing `logging at ...` line:
  `crate::privacy::log_start(inline);`.
- Correct the `ThreadedLog` comment: a record is now really one channel send, of whole lines; the
  writer thread also scrubs.

#### B3. `src/forward.rs`

`drain`: after the queue lock is released, map the batch:
`let message = crate::privacy::forward_text(message);` then `f(level, message)`, inside the
existing `IN_FORWARD` guard. (The wire truncation in `protocol.rs`, 2048 bytes at encode time,
happens later: it can shorten a tag or a placeholder at the very end of a message, it cannot
bring anything back.)

#### B4. `src/solo_rules.rs`

Append at the END of all three (sizes 90 -> 91, or the current size + 1 if other specs of this
date landed first):

- `enum Live`: `LogPrivacy`.
- `LIVE_NAMES`: `("log_privacy", "the run log and forwarded lines carry player ids only as keyed peer tags and no user folder name; switched off, lines are written as they are and the launcher still cleans what it sends (logger.rs writer thread, privacy.rs)")`.
- `LIVE_ON`: `const { AtomicBool::new(true) }`.
- `LIVE_FILE_STAMP`: a value not used before (`"[defaults 2026-12-05a]"` or the next free letter).
- `/// Live switch `log_privacy` (for logger.rs, forward.rs, privacy.rs).`
  `pub fn live_log_privacy() -> bool { live(Live::LogPrivacy) }`

The switch gates only the three sinks marked "yes" in the table above. The key, the header and
the source statements are not switchable (a change mid-run would split one player into two
tags).

#### B5. `src/diag.rs`

- The `steam` section's field `own_id` becomes `own_tag`:
  `self_steam_id().map_or_else(|| "(resolving)".to_string(), unseamless_core::diagnostics::peer_tag)`.
- New section after `steam`: `let sec = r.section("log privacy"); for (k, v) in crate::privacy::fields() { sec.field(k, v); }`.
  It is logged as `---- log privacy ----` with its keys padded to 18 characters (the longest are
  `secret_catch_lines` and `dropped_long_lines`).

#### B6. `src/config.rs`

- Line 43 (`config at {} is malformed ({e}); using defaults`): `{e}` becomes
  `unseamless_core::scrub::toml_error(&e, &text)`.
- `pub(crate) fn random_key() -> [u8; 32]` from `random_bytes(32)`.

#### B7. Statements that print an id (text changes only; no read, hook or order changes except
the three look-ahead reads)

| File, line, text to find | Change |
|---|---|
| `steam.rs:110` `steam: own SteamID {id} (via` | `{}` with `peer_tag(id)` |
| `steam.rs:170` `implausible SteamID {id:#018x}` | `implausible SteamID (upper half {:#010x}, lower half {})` with `id >> 32` and `zero` / `nonzero` |
| `steam.rs:1676` lobby probe `lobby={}` | `set` / `0` instead of the value (a one-off probe verdict nothing reads; the other statements that print a lobby id keep it, see "Not doing") |
| `saves.rs:259` `co-op saves: redirecting {path} -> {coop} ({api})` | `crate::privacy::path(&path)`, `crate::privacy::path(&coop)`; the `LOGGED_REDIRECTS` key above it is untouched |
| `session_probe.rs:1134` ADD-PEER | drop `={pi0:#x}` and `={key0:#x}`; keep the two tags: `[peerInfo]=({}) [key]=({})` |
| `session_probe.rs:1450` conn-table | `[conn+0x138](key)={}` with the tag only |
| `session_probe.rs:1638` peer-register FAILED `key={key:#x}` | `key={}` with `peer_tag(key)` |
| `session_probe.rs:1681` `words={descriptor:#x?}` and `:1794` `descriptor={descriptor:#x?}` | `[{}]` with every word through `crate::privacy::word(w as u64)`, joined by `, ` |
| `session_probe.rs:2428` P2P-EVENT `rcx/rdx/r8`, `:3981` `log_initiation` `rcx..r9` | each `{}` with `privacy::word(..)` (the registers are `u64`; `log_initiation` loses its zero padding). In `log_initiation` the message's last clause `(rdx/r8/r9 may carry a raw peer SteamID64 — do not share this log verbatim)` becomes `(a peer id prints as its tag)` |
| `session_probe.rs:3611` `+0x7f8={after_7f8:#x}`, `:3943` `[+0x128]peer={peer:#x}`, `:4925` `+0x7f8 identity={identity:#x}`, `:5459` `+0x128 peer={peer_field:#x}` | each `{}` with `privacy::word(value as u64)` (the four values are `usize`) |
| `session_probe.rs:4585` `sender id {sender:#x} == own id` | `sender id {} == own id` with `0` / `nonzero` (a 32-bit account id has no shape the sink could catch) |
| `net_trace.rs:139` `fn head(data, len)` | read `(len as usize).min(8 + 7)` bytes with the existing `peek`, return `scrub::hex_head(&bytes, 8)` |
| `net_trace.rs:176` side-channel head | `scrub::hex_head(&bytes[..bytes.len().min(8 + 7)], 8)` in place of the `head` vector and its `join` (never the whole frame: the helper looks at everything it is given) |
| `session_probe.rs:1822` native-receive `first={bytes:02x?}` | read `usize::min(len as usize, 8 + 7)` bytes; print `first=[{}]` with `hex_head(&bytes, 8)` |
| `session_probe.rs:2179` GAME-SENDP2P first bytes | read `usize::min(len as usize, 32 + 7)`; print `[{}]` with `hex_head(&bytes, 32)`; `{dump_len}` stays `min(len, 32)`; the message's last clause becomes `(RE-only; ids print masked)` |
| `session_probe.rs:2327` stall-B `connect_obj[+0x5a8..+0x5c8]` | still exactly 0x20 bytes read; print `[{}]` with `hex_head(&obj, 0x20)`. No look-ahead: the read stays inside the stated bounds, and none is needed, because the window starts on an 8-byte boundary of the object and a 64-bit field of it is 8-byte aligned, so an id lies wholly inside the window or wholly outside |
| `session_probe.rs:3971-3975` comment ("do not share this log verbatim") | say the values go through `privacy::word` and the sink |

`coop_messages.rs`: the body of `show` moves into
`pub fn show_logged_as(text: &str, log_text: &str)`, which shows `text` and uses `log_text` in its
two log lines (`(not shown on screen)` and `shown:`); `pub fn show(text: &str)` calls
`show_logged_as(text, text)`. In `tick()`, the join announcement becomes
`show_logged_as(&format!("{who} has joined your Unseamless session"), &format!("{} has joined your Unseamless session", unseamless_core::diagnostics::peer_tag(id)))`.
(If spec 05's change to `show` lands first, apply the same split to its version: the queueing
code is not touched here.)

#### B8. `src/coop.rs`, `src/overlay.rs`

- `ForwardedLogSnapshot` gets `rewrites: u64`, filled in `stage_forwarded_logs` from
  `peer.log_bundle().privacy_rewrites()`.
- `persist_forwarded_logs` gets two more caller-owned values (`last_logged_rewrites: &mut Option<u64>`,
  `last_rewrite_log: &mut Instant`). After a successful write, when the count differs from the
  last logged one and (it was never logged or 60 s passed): log
  `forwarded logs: {records} record(s), privacy rewrites on arrival: {n}`.
- `overlay.rs` `export_bundle_to_disk`: build the header in two steps
  (`let mut info = RunInfo::from_config(..); info.privacy = crate::privacy::header_value();
  let header = info.header_block();`), and after `export_bundle_with_forwarded_summary(..)`:
  `let bundle = crate::privacy::text(&bundle);` (adds this PC's env literals to the shapes; the
  log tail comes from the on-screen ring, which no sink has cleaned).

Path statements (`logger.rs:190`, `config.rs:37/49/60`, `mods.rs:44/49`, `coop.rs:431/434/452`,
`overlay.rs:1627/1631`, `flag_sync.rs:1568`) are NOT changed: the sink masks them.

### C. The launcher (`crates/launcher`)

#### C1. `src/update.rs`

- Line 256 (`unseal`, the opened sealed settings): keep the lossy text in a variable and map the
  error with `unseamless_core::scrub::toml_error(&e, &text)`.
- Line 265: `format!("the config does not parse: {}", unseamless_core::scrub::toml_error(&e, &text))`.
- Line 278: `set {section}.{k} = {v}` prints `<redacted>` for `v` when
  `scrub::secret_key_name(k)`. Line 283: `set {section} = {other}` likewise for `section`.
- New `pub fn config_password(dir: &Path) -> Option<String>`: `[session].password` of
  `dir/unseamless-coop/unseamless_coop.toml` when the file parses and the password has at least
  `unseamless_core::config::MIN_PASSWORD_LEN` characters. Never logged.

#### C2. `src/standalone.rs`

- `struct Log { path: Option<PathBuf>, scrub: Scrubber }`; `Log::open` builds
  `Scrubber::from_env(Tags::Mask)`; `Log::line` writes
  `scrub::contained_text(&self.scrub, text, &mut Hits::default())`. No key, so no tag is ever
  printed here: an id becomes `<steam-id>`.
- Both `logsend::send` calls pass `&|line| log.line(line)`.

#### C3. `src/logsend.rs`

`pub fn send(dir: &Path, session: &Session, note: &dyn Fn(&str)) -> Result<String, String>`:

Steps 2 to 6 are one function,
`fn stage(folder: &Path, game_pid: u32, password: Option<&str>) -> Result<Staged, String>`
(`folder` = `dir/unseamless-coop`; `Staged` = the staging folder, the staged names relative to
it, and the counts of step 6), so they can be tested without a webhook. `send` does step 1,
calls `stage(&folder, session.game_pid, update::config_password(dir).as_deref())`, passes the
step-6 line to `note`, then does steps 7 and 8.

1. Webhook check as today.
2. Remove every folder in `unseamless-coop/` whose name is `send-` followed only by digits (left
   by an interrupted send; nothing else makes that name) with `remove_dir_all`; one that cannot
   be removed is left alone, unless it is this send's own. Create
   `unseamless-coop/send-<game pid>/logs/`. From here on, a failure to create or write anything
   inside the staging folder ends the send: remove the folder and return
   `Err("staging the logs: <why>")` (`<why>` is the `io::Error` text, which names no path). An
   input that cannot be opened or read is not a failure: it is skipped and counted (step 6). The
   originals are never zipped.
3. Key: `Some(password)` -> `Tags::Key(unseamless_core::crypto::peer_tag_key(password))` and
   `kf = unseamless_core::crypto::key_fingerprint(..)` (core's `crypto`, not the launcher's own
   `crypto.rs`); `None` -> `Tags::Mask`, `kf = none`.
4. `launcher.log`: read it whole, split into lines with `split_inclusive(|b| *b == b'\n')` (the
   terminators stay, so the kept part is the file's own bytes), keep the lines from index
   `session_tail(&lines)` on, and run them through `scrub::copy_scrubbed(&scrubber, .., check = true)`
   into `send-<pid>/launcher.log` (scrubber: `from_env` with the step-3 tags; a second one,
   `from_env(Tags::Mask)`, is built once for step 5).
   `pub fn session_tail(lines: &[&[u8]]) -> usize`: the larger of (a) the index of the
   second-last line that contains `] launcher start`, 0 when there are fewer than two, and
   (b) `lines.len().saturating_sub(400)`. (The second-last start keeps the update hand-over,
   where a replaced launcher starts the new one.) A `launcher.log` that is missing or cannot be
   read is skipped and counted like any other input.
5. Each `logs/*-<pid>.log` (today's name test: the name ends with `-<pid>.log`).
   `pub fn header_kf(head: &[u8]) -> Option<String>` is given the file's first 4096 bytes and
   returns the text between `kf=` and the next `,`, space or line end on the first line that
   starts with `privacy     = keyed-1` (the header line, which comes before the config block).
   Then:
   - the launcher has no key (step 3 gave `Tags::Mask`): the mask scrubber, no mismatch counted;
   - no such line (the log of an older build): the step-3 scrubber;
   - the same `kf` as step 3: the step-3 scrubber;
   - anything else (another password, or `random`): the mask scrubber for this file, and one key
     mismatch counted.
   Stream the file (`BufReader`) through `copy_scrubbed(.., check = true)` into
   `send-<pid>/logs/<name>`. A file that cannot be opened or read is skipped and counted (a
   half-written staged copy of it is removed).
6. When nothing was staged: remove the folder, `Err("no log files to send")`. Otherwise the
   counts go back to `send`, which hands `note` one line (see "Log lines"): files, id /
   user-folder / old-tag / secret hits (the sums of `FileStats::hits` over the staged files:
   `ids()`, `paths`, `old_tags`, `secrets`), withheld lines, the key, key mismatches, skipped
   files.
7. `tar` as today but with `-C unseamless-coop/send-<pid>` and the staged names (`launcher.log`,
   `logs/<name>`), so the zip layout is unchanged. Remove the staging folder whether or not `tar`
   worked. Size check and POST as today.
8. `summary(session, crash_dump, withheld)`: appends ` (N lines withheld by the privacy check)`
   before the final full stop when N > 0.

### D. The release tool and the scripts

#### D1. `crates/launcher/src/release.rs`

- `repo_root`: accept the fourth or the fifth ancestor (first one that has `Cargo.toml` and
  `crates/launcher`), so the tool also runs from `target\publish\<triple>\release\`.
- **Release gate** in `cmd_pack`, right after the DLL and the launcher are read and before
  anything is written:
  `fn profile_strings(bytes: &[u8], profile: &str, user: &str) -> (usize, usize)` counts, ASCII
  case-insensitively, in UTF-8 and in UTF-16LE: `:\Users\` and `:/Users/` after a letter; the
  value of `USERPROFILE`; and the value of `USERNAME` bounded by non-alphanumerics (UTF-8 only
  when it has 5 or more bytes, UTF-16LE when it has 3 or more characters; shorter: not searched,
  said in the output; a variable that is not set is not searched either, also said in the
  output). The pair is (UTF-8 count, UTF-16 count). Any count above 0 in either file:
  `Err("release gate: <file> holds N profile path string(s) (utf-8 A, utf-16 B): it was not built from the neutral cargo home; publish with scripts\win\publish.ps1 (nothing was written)")`.
  Otherwise print the gate line of "Log lines".
- **New subcommand**
  `unseamless_release scrub <in> (--out <dir> | --count) [--config FILE] [--no-tag-map]`:
  - `main` gets the arm `Some("scrub") => cmd_scrub(&args[1..])`. `<in>` is `args[1]` and must
    be an existing folder; exactly one of `--out <dir>` and `--count` must be given; anything
    else is the usage error (exit code 1, like every `Err` of this tool). Optional:
    `--config FILE`, `--no-tag-map`.
  - Key: `group_password(--config, default run\unseamless-coop\unseamless_coop.toml)`, accepted
    only when it also has `unseamless_core::config::MIN_PASSWORD_LEN` characters (the DLL's
    rule; `group_password` counts bytes) -> `Tags::Key(unseamless_core::crypto::peer_tag_key(..))`
    (core's `crypto`; the tool's own `mod crypto` is the launcher's file); when there is
    none: `Tags::Mask` and the line `scrub: no co-op password found; ids are masked, not tagged`.
    Scrubber: `from_env(tags)` (this PC's own folders help with the owner's own logs). With the
    group's password as the key, a player's tag in a scrubbed old log equals that player's tag
    in every new log.
  - `--out`: refuse when `<dir>` exists (`Err`, nothing written). Walk `<in>` recursively
    (folders in name order; a link or junction is not followed). Every `.log` and `.txt` file
    goes through `copy_scrubbed(check = true)` to the same relative path under `<dir>`, with
    the file name itself (not the folder names) passed through `scrubber.line` (forwarded files
    carry a tag in their name); `.json` files are copied unchanged; everything else (`.zip`,
    `.toml`, ...) is skipped and counted. Any read or write error is an `Err` naming the path
    relative to `<in>` (exit code 1; what was written so far stays, the caller decides).
    Unless `--no-tag-map` is given or the tags are `Tags::Mask`, and only when at least one old
    tag was met, write `<dir>.tag-map.txt` beside (not inside) the output: one
    `old tag -> new tag` line per distinct old tag (collected by scanning the input lines for
    the T1 shape), and print
    `the tag map is private (an old tag can be turned back into a Steam ID)`. Print the totals
    line of "Log lines". Exit code 0, also when lines were withheld.
  - `--count`: write nothing; print per file and in total how many ids, old tags, user folders
    and secrets the scrubber would change and how many lines the check objects to before and
    after scrubbing. Exit code 0 when all totals are 0, else 3.
  - `<in>` is never modified and nothing is ever deleted.
  - Usage text and module doc updated.
- `group_password` and the `friend-settings.toml` read: `{e}` of a TOML error becomes
  `unseamless_core::scrub::toml_error(..)` (the publish console gets pasted into chats).
- `friend_readme`: replace the sentence "They show your Steam ID and your Windows user name (in
  file paths)." with "Steam IDs and Windows user folder names are replaced before anything is
  sent."

#### D2. `scripts/win/publish.ps1`

- New parameter `[string]$CargoHome = ''`.
- New step before `build`, `neutral cargo home`:
  - `$homeSrc` = `$env:CARGO_HOME` when set, else `%USERPROFILE%\.cargo`.
  - When `$homeSrc` already lies outside `%USERPROFILE%`: `$neutral = $homeSrc`, no mirror.
  - Otherwise `$neutral` = `$CargoHome` when given, else `<repo>\target\publish-cargo-home`.
  - "Lies under / outside" is tested on full paths (`[IO.Path]::GetFullPath`), ignoring case,
    with a trailing `\` added to both sides.
  - When `$neutral` lies under `%USERPROFILE%`: throw
    `the publish cargo home must be outside your user profile: pass -CargoHome <folder>; nothing was built or published`.
  - The mirror folder is this script's alone, because `robocopy /MIR` deletes whatever the
    source does not have. When `$neutral` exists, is not empty and does not hold the file
    `.unseamless-publish-mirror`: throw
    `<folder> holds other files and is not a publish mirror: pass a new or empty folder to -CargoHome; nothing was built or published`.
    Otherwise create the folder and that marker file (one line of text) before the first copy.
  - For `registry` and `git` (each only when present under `$homeSrc`):
    `robocopy <src> <dst> /MIR /R:1 /W:1 /NFL /NDL /NJH /NJS /NP`; an exit code of 8 or more:
    throw `mirroring <part> failed`. Reset `$global:LASTEXITCODE = 0` afterwards (robocopy
    answers 1-7 for success). Nothing is downloaded; `bin`, `credentials.toml` and `config.toml`
    are not copied.
- `build`: set `$env:CARGO_HOME = $neutral`, run
  `cargo build --offline --release --target-dir target\publish`, and restore the variable in a
  `finally` (remove it when it was not set). Tests keep the normal cargo home and target folder.
- `$tool` = `target\publish\x86_64-pc-windows-msvc\release\unseamless_release.exe`.
- Merging with spec 05: its serial variable is set around the same build command; its notices
  builder may read either cargo home (same contents); its `stage-run.ps1 -From dist\release-<n>`
  is independent of the target folder.

#### D3. `scripts/win/fetch-logs.cjs`

For each new attachment:

1. Download the attachment into `dist/session-logs/.incoming/<message id>_<attachment id>/`
   under its cleaned file name (today's `a.filename.replace(/[^\w.-]/g, '_')`), replacing a file
   held there by an earlier run.
2. Find the tool: the first that exists of `target\publish\x86_64-pc-windows-msvc\release\unseamless_release.exe`
   and `target\x86_64-pc-windows-msvc\release\unseamless_release.exe`. None: extract nothing,
   keep the download, print `held: <key> (unseamless_release.exe is not built)`, do not mark it
   seen, continue.
3. Make `<incoming>\raw\` empty (remove it if an earlier try left it). A `.zip` is extracted
   into it with `tar` as today; any other attachment is copied into it as it is. If the session
   folder already exists, remove it (the key is not in `fetched.json`, so it can only be what an
   earlier failed try left), then run
   `unseamless_release scrub <incoming>\raw --out <session folder> --no-tag-map`
   (`execFileSync`, its output captured). Exit code 0: write `message.txt` into the session
   folder, delete the incoming folder (download and raw extraction), mark seen, print the `new:`
   line as today and under it the tool's own `scrub:` totals line. Those totals say what the
   upload still held when it arrived: all zeros means the friend's PC had already cleaned it.
   Otherwise (a non-zero exit code, or `tar` failed): delete the session folder and `raw`, keep
   the download, print `held: <key> (the scrub failed)`, do not mark it seen.

The `--all` listing leaves out `.incoming` next to `fetched.json`.

`dist/session-logs/<session>/` then only ever holds scrubbed files, also for an upload from a
friend whose update did not arrive (old launcher, raw zip): its ids and old tags become the same
keyed tags the host's log shows. Header comment updated.

#### D4. Docs

- `docs/FRIEND-TEST-RUNBOOK.md` (the two privacy notes near lines 48-54 and 212) and
  `docs/RUNG3-DRIVE-RUNBOOK.md:287-289`: raw logs are scrubbed at the file sink and again by the
  launcher; tags are keyed (`peer-k...`); a log written with the switch off or by a build before
  this change is not clean on disk.
- `docs/PORT-2.7.2.0.md`: a short entry (rules, key, switch, the tool, the neutral publish build).

## Failure paths

| What fails | What happens |
|---|---|
| The scrubber panics on a line (any sink) | that line becomes `<line dropped by the privacy scrub: N bytes>`; the hook stays silent; `scrub_panics` counts it; the next line is scrubbed normally |
| A line is longer than 64 KiB | placeholder; `dropped_long_lines` counts it |
| The writer thread cannot start | the inline writer scrubs under the same rules; one warning line |
| A tag was computed before `privacy::init` | core already fixed a random key; `kf=random` in the header; one warning line; tags are still not reversible, but differ from the partner's |
| Something scrubbed before `privacy::init` | that scrubber (shapes and env literals, no lobby token literal) stays; one warning line |
| An input log cannot be read at send time | it is left out; `skipped` counts it; the rest is sent |
| The password is too short | random key, `kf=random`; the game stops at the existing password guard |
| The live switch is off | the run file and forwarded lines are written as they are (`raw_lines` counts them); the host still scrubs on arrival; the launcher still scrubs what it sends |
| The launcher finds no valid password | everything it has to rewrite becomes `<steam-id>`; `key none` in its line |
| A run log was keyed with another password | its leftovers are masked, `key mismatch 1` |
| The check objects to a line | only that line is withheld; the upload goes ahead; the count is in the launcher log and the Discord summary |
| Staging fails (disk, permissions) | `logs: not sent (staging the logs: ...)`; nothing is sent; no original is ever zipped |
| `robocopy` or the neutral build fails | publish stops before signing; nothing is published |
| A built file still holds a profile path | `pack` fails before anything is written; nothing is published |
| The scrub tool is missing or fails in `fetch-logs` | the zip is kept under `.incoming`, nothing raw is unpacked into `session-logs` |

Nothing here needs a message on the game's own message line (`coop_messages::show`): no failure
changes what a player can do, and both shipped configs hide `crate::notify` toasts anyway.

## Live switches

| Name | Description text | Default |
|---|---|---|
| `log_privacy` | the run log and forwarded lines carry player ids only as keyed peer tags and no user folder name; switched off, lines are written as they are and the launcher still cleans what it sends (logger.rs writer thread, privacy.rs) | on |

## Log lines

Run log header (both PCs)
- `privacy     = keyed-1 kf=<4 hex>, user folders masked` (or `kf=random`)

Run log, at start
- `log privacy: <on|off> (live switch log_privacy), key kf=<4 hex|random>, profile folders known: <N>`
- `log privacy: the co-op password is too short; tags use a random key for this run` (warn)
- `log privacy: a tag was made before start-up; tags use a random key for this run` (warn)
- `log privacy: the scrubber was built before start-up; the lobby token is not masked` (warn)
- `log privacy: scrubbing on the logging thread (no writer thread)` (debug-assertions builds, and
  a release build whose writer thread did not start)

Run log, changed statements
- `steam: own SteamID peer-k<8 hex> (via SteamAPI_SteamUser_v<nnn>)`
- `co-op saves: redirecting %APPDATA%\EldenRing\peer-k<8 hex>\ER0000.sl2 -> %APPDATA%\EldenRing\peer-k<8 hex>\ER0000.<ext> (<api>)`
- `net: +<ms> ms read 0x36 <name> from peer-k<8 hex> <len> B ... [.. .. .. .. 01 00 10 01 <peer-k<8 hex>>] (...)`
- `session-probe:   conn-table[<i>] ... [conn+0x138](key)=peer-k<8 hex>`
- `session-probe: base-data 0x08 sender id <0|nonzero> == own id (...)`
- `coop_messages: shown (queued=true): peer-k<8 hex> has joined your Unseamless session` (host). The
  two log lines of `show` are `coop_messages: shown (queued=<bool>): <text>` and
  `coop_messages: not shown (<why>): <text>`; the join announcement is logged with the tag in either
  form, so neither carries the persona name.
- `forwarded logs: <n> record(s), privacy rewrites on arrival: <n>` (host)

Diag dump, at boot and every 30 s (the keys are padded to 18 characters, as the report does for
every section; a search has to allow for the spaces, for example `id_catch_lines +=`)
```text
---- log privacy ----
switch             = on
key                = kf=<4 hex>
lines              = <n>
raw_lines          = 0
id_catch_lines     = 0
first_id_catches   = (none)
path_catch_lines   = <n>
secret_catch_lines = <n>
old_tag_lines      = <n>
dropped_long_lines = 0
scrub_panics       = 0
scrub_avg_ns       = <n>
slow_lines         = <n>
```
and, in the steam section, `own_tag = peer-k<8 hex>` (`(resolving)` until Steam answered).

Placeholders inside logs
- `<line dropped by the privacy scrub: <N> bytes>`
- `<line over 65536 bytes dropped by the privacy scrub>`
- `<line <N> withheld by the privacy check: <id-digits|id-hex|id-bytes|old-tag|user-folder>>`

Forwarded file header (host)
- `privacy = keyed-1 kf=<4 hex>, rewrites on arrival = <n>`

`launcher.log`
- `[<secs>] logs: scrubbed <F> file(s) before sending (ids <I>, user folders <U>, old tags <T>, secrets <S>, withheld <W>; key kf=<4 hex>|none, key mismatch <M>, skipped <K>)`
- `[<secs>] logs: sent <F> file(s), <K> KB to the log channel` (as today)
- `[<secs>] logs: not sent (staging the logs: <why>)`

Publish console
- `release gate: 0 profile strings (utf-8 0, utf-16 0) in 2 files`
- `error: release gate: <file> holds <N> profile path string(s) (utf-8 <A>, utf-16 <B>): ...`

Scrub tool
- `scrub: <F> file(s), <L> lines: ids <I>, old tags <T>, user folders <U>, secrets <S>, withheld <W>; skipped <K> other file(s); key kf=<4 hex>|none`
- `scrub: no co-op password found; ids are masked, not tagged`
- `the tag map is private (an old tag can be turned back into a Steam ID)`
- `count: <F> file(s): ids <I>, old tags <T>, user folders <U>, secrets <S>, objections before <B>, after <A>`

## Tests

Test ids are built in the test code as `(0x0110_0001u64 << 32) | account` with made-up account
numbers; no real id is written anywhere.

`unseamless-core`, `scrub.rs`
- `an_id_in_every_printed_form_becomes_the_same_tag`: decimal, `{:#x}`, `{:#018x}`, bare 15 and 16
  hex digits in both cases, a little-endian dump with spaces and with `, `, a big-endian dump.
- `two_ids_get_two_tags_and_another_key_gives_other_tags`.
- `numbers_that_are_not_ids_are_left_alone`: flag and entity ids, `0x1423FF8B0`,
  `0x00007ff6abcd1234`, `m60_42_36_00`, `0x3c2a2400`, a run id (`<secs>-<pid>`), an RFC 3339 stamp
  with 7 fraction digits, a 19-digit number, `12345678901234567`, an 18-digit number that starts
  like an id, a 64-hex hash, a 32-hex proof, `[48, 8b, c4, 57, 41, 54, 41, 55]`.
- `the_id_range_ends_are_exact`: the lowest and highest value of the range change; one below and
  one above do not.
- `a_fraction_is_not_an_id`.
- `byte_dump_edges`: fewer than four tokens before the little-endian constant (masked, no tag);
  the big-endian constant with 0, 2 and 4 tokens after it; the constant alone.
- `an_old_tag_and_its_raw_id_become_the_same_new_tag`, and
  `scrubbing_twice_changes_nothing` (over the whole test corpus).
- `mask_mode_never_prints_a_tag`.
- `profile_paths_are_masked`: the env literal in mixed case, with forward slashes, with doubled
  backslashes, after `\\?\`; a name with spaces followed by a separator; a name at the line end;
  a redirected `APPDATA` that is not under `Users`; another user's `.cargo\registry` path with no
  env values at all; `\\server\C$\Users\<name>\x`; `\\pc\Users\<name>\x`; `Z:\home\<name>\x`;
  `/var/home/<name>/x`; `Z:\run\media\<name>\disk`; `C:\Users\Public\x` and `C:\Users\Default\x`
  unchanged; a 200-byte prose tail after a bare `C:\Users\<name>` is not swallowed.
- `non_ascii_names_never_panic`: a dotted capital I, a sharp s, CJK, and a line whose bytes end in
  the middle of a character (through `line_bytes`).
- `random_input_never_panics_and_valid_text_stays_valid`: 20,000 lines from a fixed-seed
  generator that mixes random bytes with fragments of every rule's trigger.
- `secrets_are_redacted`: a TOML error echo of a password line; `password = "<redacted>"` and
  `password = ""` unchanged; `(wrong co-op password)` unchanged; `token == 0` unchanged; a
  webhook link; the lobby token literal.
- `text_keeps_its_line_endings`.
- `the_check_accepts_everything_the_scrubber_wrote` and `the_check_objects_to_each_raw_form`.
- `a_panicking_line_is_dropped_and_counted` (a test-only scrubber field that panics on a marker):
  placeholder, `in_scrub()` false afterwards, the counter went up, the next line is scrubbed.
- `the_framer_joins_fragments_into_lines`: `...key=0x`, the digits and the rest pushed as three
  fragments give one scrubbed line; a multi-line push; a line over `MAX_LINE` gives `TooLong`
  once and the next line is whole; `finish`.
- `hex_head_masks_ids_at_the_window_edge`: id at offset 0 of 8 shown; id at offset 6 with the
  look-ahead bytes present (two masked tokens and the tag); the same without look-ahead bytes
  (unchanged, by contract); big-endian; input shorter than `show`.
- `copy_scrubbed_withholds_only_the_objected_line`.
- `a_toml_error_carries_no_source_text`: a broken password line, an unquoted all-digit password
  (wrong type), and a value of the wrong type that contains an escaped double quote: no result
  contains any part of the value.
- `byte_dump_ids_follow_their_byte_order`: the little-endian and the big-endian dump of one id
  both get that id's tag; in mask mode neither gets an insert.

`unseamless-core`, `crypto.rs` and `diagnostics.rs`
- `the_three_password_domains_are_separated` (extends the existing two-domain test).
- `the_key_fingerprint_is_four_hex_and_follows_the_key`.
- `peer_tag_is_stable_and_hides_the_raw_id`: updated to `starts_with("peer-k")` and length 14.
- `the_same_key_gives_the_same_tag_and_matches_the_old_tag_route`:
  `tag_from_low32(k, fnv_low32(id)) == peer_tag_with(k, id)`.
- `the_bundle_scrubs_on_arrival_and_counts_it`; `forwarded_artifacts_are_per_peer_ordered_and_scrubbed`
  keeps passing and also finds the `privacy =` header line.
- `the_header_prints_the_privacy_line_when_set`.

`launcher`
- `session_tail_starts_at_the_second_last_start` (none, one, two, five starts; the 400-line cap).
- `header_kf_reads_the_fingerprint` (present, absent, `random`; a `kf=` on a later line that is
  not the header line is not read).
- `the_summary_says_how_the_game_ended`: updated for the withheld count.
- `staging_never_copies_an_original` (a temp folder with a raw launcher log and a raw run log:
  the staged files contain no id form, no user folder, the right number of lines). The staging
  part of `send` is its own function for this
  (`fn stage(folder: &Path, game_pid: u32, password: Option<&str>) -> Result<Staged, String>`,
  `Staged` = the staging folder, the staged names and the counts of step 6), so the test needs
  no webhook and no network.
- `profile_strings_counts_both_encodings` (synthetic buffers; mixed case; short-name skip).
- `the_repo_is_found_from_both_target_folders` (the pure path part of `repo_root`).

`unseamless-coop`
- `word_tags_ids_and_prints_the_rest_as_hex` (`privacy::word`).
- `only_the_switches_that_say_they_start_off_are_off` keeps passing (the new text has no
  upper-case `OFF`).

## One-run proof

One session, two PCs (the owner hosts, a friend joins), both started a second time after they
took the update (the first start still stages lines the old launcher wrote). Evidence that
settles each unproven point:

1. **The key is the same on both PCs.** Both run-log headers:
   `privacy     = keyed-1 kf=XXXX, user folders masked` with the same `XXXX`. Different values:
   the two PCs hold different passwords (they would not link either). `kf=random`: one of the two
   warning lines says why.
2. **The sink runs.** Both run logs:
   `log privacy: on (live switch log_privacy), key kf=XXXX, profile folders known: N` with N >= 1.
3. **Every id statement is fixed at its source.** Every 30 s dump on both PCs (section
   `---- log privacy ----`; the keys are padded, so read the values, or search with
   `id_catch_lines +=`): `id_catch_lines` is 0 and `first_id_catches` is `(none)`. Any other
   value names the statements that still print a raw id (the sink caught them all the same).
4. **The scrubber never fell over.** In the last dump: `scrub_panics` 0, `dropped_long_lines` 0,
   `raw_lines` 0.
5. **Cost in Rust (the prototype was JavaScript).** `scrub_avg_ns` under 5000 and `slow_lines`
   under 0.1 % of `lines` at the end of the session. These are writer-thread times; the game
   thread never scrubs.
6. **Tags line up across PCs.** The tag in the host's `steam: own SteamID peer-kA ...` line equals
   the tag in the guest's `net: ... from peer-kA` lines, and the reverse.
7. **Paths.** Both logs: `co-op saves: redirecting %APPDATA%\EldenRing\peer-k...` (the save
   folder is under every player's profile, so this line proves the env literals and the id in a
   path on a live PC, whatever the install folder is). If the friend's install is under the
   profile, the guest log also has
   `logging at DEBUG -> %USERPROFILE%\...\unseamless-coop\logs\unseamless_coop-<run>.log` and
   `path_catch_lines` above 0, which proves the sink's path rules live as well. If no install is
   under a profile, the sink's path rules stay proven by the unit tests and by proof point 12
   (no user folder in what arrived).
8. **Byte dumps.** `net: ... 0x36 ... [.. .. .. .. 01 00 10 01 <peer-k...>]`.
9. **No persona name.** Host log:
   `coop_messages: shown (queued=true): peer-k... has joined your Unseamless session`. Search for
   `has joined your Unseamless session`, not for the whole line: every line found must name a
   `peer-k` tag and no persona name. `queued=false` (the game did not take the message) and
   `coop_messages: not shown (<why>): peer-k... has joined ...` (it could not be shown) are the
   other forms of the same statement; they carry the tag too, so each settles this point.
10. **The forward path.** On the host, the forwarded file's header reads
    `privacy = keyed-1 kf=XXXX, rewrites on arrival = 0`, and the host log has
    `forwarded logs: ... privacy rewrites on arrival: 0` and no later line with another count. A
    count above 0 means the guest's own scrub missed a line that the host still cleaned.
11. **The launcher.** The owner's own `unseamless-coop\launcher.log` ends, for the second
    session, with
    `logs: scrubbed F file(s) before sending (ids 0, user folders 0, old tags 0, secrets 0, withheld 0; key kf=XXXX, key mismatch 0, skipped 0)`
    then `logs: sent ...`. (These two lines are written after the staging, so a session's own
    upload does not hold them; they travel in the next upload, whose launcher part starts at the
    second-last `launcher start`.) Numbers above 0 there: the DLL's sink missed something the
    launcher still removed (or the switch was off); for the first session after the update they
    are expected, because the staged part still holds lines the old launcher wrote. `withheld`
    above 0: the check disagreed with the scrubber on that many lines; the upload still arrived.
    The friend's PC is settled by point 12, which reads what that launcher actually sent.
12. **What arrived.** `node scripts\win\fetch-logs.cjs` prints, under each `new:` line, the tool's
    `scrub: ... ids 0, old tags 0, user folders 0, secrets 0, withheld 0; ...` line: the zip was
    already clean when it reached this PC. Numbers above 0 mean the sender's launcher let
    something through (or is an older build); the saved folder is clean either way. Second
    opinion on the saved folders, counts only, all must be 0:
    `unseamless_release scrub dist\session-logs\<folder> --count` (exit code 0), and
    `grep -rcE '765611[0-9]{11}|765612[0-9]{11}'`, `grep -rciE '0x0?1100001[0-9a-f]{8}'`,
    `grep -rcE 'peer-[0-9a-f]{8}([^0-9a-z]|$)'`.

No game session needed
- The first publish prints `release gate: 0 profile strings (utf-8 0, utf-16 0) in 2 files`
  (today: 131 + 8 in the DLL, 37 + 0 in the launcher). A build failure in the neutral step stops
  the publish with nothing published.
- `cargo test --workspace` passes with the new tests.

## Not doing / still unknown

Not doing
- The on-screen log ring (overlay Log tab) is not passed through the sink. Its lines come from the
  same source statements, which no longer print ids; both shipped configs have the overlay off;
  the export button's file is scrubbed.
- A bare 32-bit account id cannot be recognised by any sink. The one statement that could print
  one is fixed at its source (`session_probe.rs:4585`); `privacy.rs` states the rule for new code.
- Steam lobby ids (not a person; they die with the session) and character names stay.
- A persona name can only be removed at the statement that prints it (one, fixed). The sink
  cannot recognise one.
- An install path outside the profile that happens to contain a real name is not touched.
- Crash dumps are not sent today and are not touched.
- The crash filter's log lines still depend on the writer thread getting to them before the
  process ends, as today (`flush` does not wait). Its register and stack values pass the sink
  like every other line.
- Old data. This spec builds the tool and deletes nothing. For the owner to decide afterwards:
  run `unseamless_release scrub dist\session-logs --out dist\session-logs-scrubbed` (and the same
  for the `logs` folders under `run\` and `run-p2\`), check the result, then remove the raw
  folders and their `session-*.zip` files; delete the 83 raw zips from the Discord channel (the
  message ids are the folder suffixes and the entries of `fetched.json`) or replace the channel
  and send the new link through the next release's sealed settings.
- Upstream material in the repo: `docs/SESSION-DRIVE.md` quotes two old-shape tags in six places,
  and two scripts under `scripts/re/` embed two id values of the upstream developers. Both came
  with upstream's own published notes and are left as they are.

Still unknown (settled by the proof run or the first publish)
- The Rust scrubber's real cost per line (proof point 5).
- Whether `cargo` behind the rustup proxy builds offline from a cargo home that holds only the
  mirrored `registry` and `git` folders. Expected (toolchains are found through the rustup home,
  which is not moved; the registry folder names do not depend on the home's path), but not run.
  If it fails, the publish stops before signing, with cargo's own message. (Review, 2026-12-04: a
  scratch test outside the script says it builds; see "Review fixes" at the end. `publish.ps1`
  itself is still not run.)
- Disk and time of the first publish build in `target\publish` (a full release build once; later
  ones are incremental).
- Whether the bare-user-name search of the release gate ever fires on a string that is not a
  path. Today it would not (every occurrence is inside a profile path). If it does, nothing is
  published and the message names the file.
- Who can read the Discord log channel, and how long Discord keeps an attachment after its
  message is deleted: outside the repo.
- Tags from before and after a password change cannot be compared with each other. This is
  wanted (the key is the password); `kf` shows which key a log was written with.

## Implementation notes

Built on 2026-12-04, after specs 04, 01, 02 and 05 of this batch; not run in a game, not published.
Where the code differs from the text above:

- **Numbers.** The other specs landed first: the live switch is entry 101 of the three lists (100 -> 101),
  the stamp is `[defaults 2026-12-04h]`, the PORT doc item is 94, and the line numbers quoted above no
  longer fit (every change was found by its text).
- **`coop_messages::show`.** Its two log lines read `coop_messages: not shown (<why>): <text>` and
  `coop_messages: shown (queued=<bool>): <text>` in the tree (spec 05's version); `show_logged_as`
  keeps those texts and only swaps the text. The proof line for point 9 is therefore
  `coop_messages: shown (queued=true): peer-k... has joined your Unseamless session`.
- **P3 keeps no names.** `Public`, `Default`, `Default User` and `All Users` are kept under `Users`
  (P2) only. Under a Linux home every non-empty folder is masked, which is what the check's
  `user-folder` rule expects (it has no kept names for that shape); otherwise the launcher would
  withhold such a line.
- **S1 and S2 edges.** When the first secret-named key of a line has anything but an exempt value
  after its `=`, everything after that `=` goes, also a second key. S2 redacts the digits after
  `/api/webhooks/` also when no `/` and token follow them.
- **The framer.** A whole line over `MAX_LINE` that arrives in one piece is answered with `TooLong`
  too (not only one that grows past the limit without a newline), so the placeholder and the count
  are the same either way. `finish` does not end a skip (the writer thread calls it between the
  pieces of an over-long record).
- **The release gate counts places.** One profile path matches the builder's profile folder, the
  `Users` shape and the bare name at once; it is counted once, so the numbers are strings, as in
  "What is true today". The gate's line is followed by one more line when `USERPROFILE` or
  `USERNAME` is not set, or when the name is too short to search for (the name itself is never
  printed).
- **The scrub tool.** In a scrubbed file name the characters a Windows name cannot hold become `_`
  (without a key an old tag in a name becomes `_steam-id_`; with a key nothing changes, a tag has
  none of them). The tool prints the tag map's path above the "private" line. `--count` prints a
  per-file line only for a file with something to report, then the totals line.
- **`stage`.** When this send's own staging folder from an earlier try cannot be removed, the send
  is refused (`staging the logs: an older staging folder could not be removed`): its old contents
  would otherwise be zipped along.
- **`fetch-logs.cjs`.** A message with more than one attachment gets one session folder per
  attachment (`<date>_<who>_<message id>_<attachment id>`): "remove the session folder if it exists"
  would otherwise delete the first attachment's folder when the second is handled. A message with one
  attachment (what the launcher posts) keeps today's folder name. The run ends with a line that says
  how many downloads are held.
- **`publish.ps1`.** A relative `-CargoHome` is taken from the repo root; an unset `USERPROFILE`
  stops the publish. `notices.rs` `was_built` also looks in the publish build's `deps` folder
  (`target\publish\x86_64-pc-windows-msvc\release\deps`): with the published files built there, the
  "never built for this target" check would otherwise only see the plain build.
- **Docs.** The forwarded file's name in `docs/FRIEND-TEST-RUNBOOK.md` reads `peer-kXXXXXXXX` now.
- **Cost.** One look at a line (`Seen::of`) says which rules can match it at all, and the others are
  skipped ("a pass whose trigger bytes are absent may be skipped"). An ignored test,
  `scrub_cost_per_line`, prints the cost on made-up lines of the shapes a run log holds: about
  1,200 ns a line in the release profile on this PC (4,700 ns before the skip). This is a bench of
  the rules alone, not proof point 5 (the writer thread's own `scrub_avg_ns` in a session).
- **Checked on the logs on disk (offline, counts only).** The built tool's count mode, without a
  key, over the three log folders of this PC (`dist\session-logs`, 257 files; `run\` and `run-p2\`
  logs, 51 and 5 files): the rules change 6,131 ids, 395,016 old tags and 889 user folders, the check
  objects to 395,619 lines as they are and to **0** lines after the rules ran. So on about a million
  real lines the rules and the independent check agree, and nothing the check knows is left. Nothing
  was written.
- **Not verified here.** `publish.ps1` was parse-checked and `fetch-logs.cjs` syntax-checked; neither
  was run, and no publish build was made, so the "Still unknown" points about the neutral cargo
  home stand as written. The release gate ran on made-up bytes only: the files of a plain local
  build hold the profile path and are refused by design.

### Review fixes

Three reviews of the built change, 2026-12-04; each finding was checked against the code. Nothing
of this ran in a game or in a publish either.

- **The proof text for point 9.** "Log lines" and proof point 9 now give the texts the code logs
  (`coop_messages: shown (queued=<bool>): ...` and `coop_messages: not shown (<why>): ...`); they
  still read `shown: peer-k...`, which no build prints.
- **The switch off means no limit either.** `ScrubWrite` framed every fragment whatever the switch
  said, so with `log_privacy` off a line over 64 KiB still became the placeholder (before this
  spec it was written whole). Now, with the switch off, the bytes are written as they come, without
  framing; `raw_lines` counts their newlines. What the framer holds from the time the switch was on
  is settled first: the start of an unfinished line goes out unscrubbed like its rest, and the tail
  of an over-long line that already got its placeholder goes by (`LineFramer::skipping`). Tests in
  `logger.rs`: `with_the_switch_on_lines_are_framed_scrubbed_and_limited`,
  `with_the_switch_off_everything_is_written_as_it_is`,
  `switching_off_inside_a_line_loses_and_repeats_nothing`. In B2 above, `write` and `flush` take
  the switch's state once per call (`write_as`, `flush_as`), not once per line.
- **The look-ahead of a read message stays inside the handler's buffer.** `net_trace.rs` `head`
  read up to 15 bytes bounded only by the length the game's per-member read answered. Nothing in
  the repo shows that this length can never be larger than the buffer the handler passed, so the
  read is now bounded by that buffer's size too (`head_len(len, readable)`, `readable` =
  `min(answered length, size argument)` for a read, the length for a send; test
  `the_head_is_read_no_further_than_the_message_and_the_buffer`). The counters and the printed
  length are unchanged. This is stricter than before this spec (the 8 shown bytes were read on the
  answered length alone). It rests on the fifth argument of 0x140CB7820 being the buffer size, as
  the module's notes say: if the heads of `net: ... read ...` lines in the proof run come out
  shorter than their messages (proof point 8 would show `[]` or fewer than 8 tokens for a type
  0x36 message), that reading is what to check.
- **`stage-run.ps1` after a publish.** The published files now exist only in `target\publish` and
  `dist\release-<N>`, so the call without arguments no longer restages the published build. The
  script's header says so, and without `-Manifest` it prints one note (and says it again in its
  last line) when the DLL it staged is another file than the one `dist\release-<N>\update.toml`
  lists for the last release (`dist\last-serial.txt`); the note gives the command that goes back.
  A doubt about any of those files means no note, never a failed staging
  (`Get-ReleaseLeftBehind`, tested on a made-up folder outside the repo). `AGENTS.md` was not
  changed (see "Left open" in the hand-over): its "Local test runs" bullet still calls the plain
  call "the local build" without this warning.
- **The mirror path has a limit.** `publish.ps1` refuses a mirror folder path of more than 110
  characters before anything is copied
  (`the publish cargo home path is too long for the git checkouts (N characters, at most 110): pass a shorter -CargoHome; nothing was built or published`).
  The reviewer measured it with scratch mirrors: the build still works with a mirror path of about
  117 characters and fails beyond with cargo's `failed to load source for dependency ... path too
  long`, which reads like a missing crate. The default mirror on this PC has 56 characters.
- **Reported by that review, not repeated here.** A release build made offline behind the rustup
  proxy from scratch copies of `registry` and `git` (the script's own robocopy flags, a scratch
  target folder, also with a space in the mirror path) worked, and every profile-path string of
  the built DLL and launcher pointed into the cargo home; none was left in a build from the
  mirror. That speaks for the two "Still unknown" points about the mirrored home and the bare
  user name, but it is a scratch test: `publish.ps1` and `unseamless_release pack` with the gate
  have still not run.

### Second look (2026-12-05, built, NOT run in game)

- **The session sentences carried the partner's persona name into the log.** `session_flow` (spec
  01, on by default) fills `{name}` with the roster's Steam name and showed the sentence through
  `coop_messages::show`, which logs its text: `coop_messages: shown (queued=true): You joined
  <persona name>'s world.`, and the same for "left your world", "lost connection", "closed their
  world", "is unstable" and for `session_flow`'s own two lines (`message dropped (queue full)`,
  `not shown after 10 s`). Proof point 9 did not hold. Each queued sentence now has two texts
  (`session_flow::Line`): the screen's, and the log's with the partner's tag in place of the name
  (`You joined peer-k...'s world.`; "your partner" when the roster gave no id), shown through
  `show_logged_as`. A name taken from a goodbye is a character name and stays. Test
  `a_steam_name_is_on_screen_only_and_the_log_gets_the_tag`.
- **`stage-run.ps1`'s note names the last published build.** It read `dist\last-serial.txt`, which
  also counts a build that was signed but whose publish failed; the note then gave the command that
  stages that build. `publish.ps1` now writes `dist\last-published.txt` once its push is confirmed
  and the note reads that file (`last-serial.txt` only while it does not exist yet). Run on a
  made-up folder outside the repo, like the function before.
