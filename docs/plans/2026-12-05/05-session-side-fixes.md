# 05 - Small defects the build 19 session showed

Date: 2026-12-05. Game: ELDEN RING 2.7.2.0. All paths are relative to the repo root.
Nothing in this spec was built or run. Evidence is labelled **live**, **static** or **inferred** as in 01.
Source: the sweep of everything else the build 19 session showed (after the three problems), each point re-checked
against the code and the logs for this spec. Noise-only findings are left out (see the end).

| # | defect | kind | switch |
| --- | --- | --- | --- |
| 1 | the TYPE5-VALIDATOR line prints a raw identity at its source | log text | none |
| 2 | the 8 ms network period does not step back while the partner loads; the host's own load steps back late | behaviour | `quick_net_tick` (existing, new text) |
| 3 | the grace repair line says "level now 0" | log text + one read | none (under `grace_list_repair` as today) |
| 4 | the status dump says `coop = off (no co-op password, ...)` after a normal leave | log text | none |
| 5 | the pad picture probe reads "no" for all four Controller Settings pictures | log text + one image check | none (under `pad_picture_probe` as today) |
| 6 | the guest's forwarded log "stops after 27 s" | not a stop: an unlabelled sample; say so | none |

`LIVE_FILE_STAMP` -> `"[defaults 2026-12-05d]"` (or the next free letter) for item 2's new description text. No new
switch.

## 1. The TYPE5-VALIDATOR line prints a raw identity (log privacy, spec 03 point 3)

Today
- live: both final dumps of build 19 read `id_catch_lines = 1`; the first catch is
  `session-probe: ★★ TYPE5-VALIDATOR FIRED #0 — ... [conn+0x80](identity)=...`. The log sink replaced it on both
  games, so nothing leaked, but the statement prints the raw value at its source.
- static: `crates/unseamless-coop/src/session_probe.rs` `log_type5_validator` (line ~2493) formats
  `{identity:#x}` and then `({})` with `peer_tag(identity)`.

Change
- Drop `={identity:#x}` from the format; keep the tag: `[conn+0x80](identity) {tag}`. Also say when it is zero:
  `identity 0 (none)` (the run-16 watch item was "a real id, not a handle or zero").
- Scan the other `log::` statements of `session_probe.rs` for `identity`, `steam_id`, `peer_id` or a `u64` printed
  with `:#x` / `{}` next to them; any found get the same treatment (the 2026-12-04 privacy spec meant every one).

Test: none new (format only). The privacy unit tests stay green.

Proof: both final dumps of the next run read `id_catch_lines = 0`.

## 2. The 8 ms network period and loads

Today
- live (build 19): the period switched to 8 ms 10.0 s after each game's join reset and doubled the packet rate.
  It went back to 33 ms at the guest's own reload, at the host's own load and at the leave. It did NOT step back
  while the partner loaded: the host kept 8 ms through the guest's 4.5 s death reload (18:56:59.9-18:57:04.4).
  That load did not stall.
- live: the guest's phantom stayed `status=2 (Active)` in the host's player set during the whole reload
  (presence-probe 18:57:00-18:57:04), so the rule "another player's character is not in this game" never fired. The
  host did read the game's own "member warping" packet (0x65) and later the mod's "finished loading" word
  (`KIND_LOADED`, 18:57:04.28).
- live: the host's own follow-travel load stepped back 0.2 s late and for the wrong reason: `join_speed: load step
  18` at 18:57:12.340, the 33 ms line at 18:57:12.575 with "another player's character is not in this game".
- static: `join_speed`'s step hook sets `LOADING = step <= 16`. A load of this game runs 17 (MoveMap, the in-world
  step) -> 18 (Cleanup) -> 19 (Finish) -> 0 ... 16 -> 17 (live: steps 18 at 12.340, 19 at 12.352, 0 at 13.054). So
  `loading()` reads false for the first 0.7 s of every load, until step 0.

Change
- `crates/unseamless-coop/src/join_speed.rs`: add `pub(crate) fn in_load() -> bool`: the last step seen
  (`CUR_STEP`) is known and is not 17 (`MOVE_MAP_STEP`, a named constant). `loading()` and its other users
  (instant lighting, the client check at ~774) are unchanged.
- In the same step hook, on the step that leaves 17 (17 -> 18), in a session (`boss_rules::in_session_now()`):
  `crate::progress::report(KIND_LOADING, world_load::seq(), String::new())` once per load. `KIND_LOADING` is a new
  progress kind in `net_watch.rs`; use 32 (free today: no `KIND_*` constant or dispatch arm uses it; confirm in
  `flag_sync.rs`'s progress dispatch before taking it).
- `crates/unseamless-coop/src/flag_sync.rs` (progress dispatch): `net_watch::KIND_LOADING =>
  net_watch::partner_loading(e.from)`; the existing `KIND_LOADED` arm also calls `net_watch::partner_loaded(e.from)`.
- `crates/unseamless-coop/src/net_watch.rs`:
  - `static PARTNER_LOADS: Mutex<Option<HashMap<u64, Instant>>>`; `partner_loading` inserts, `partner_loaded`
    removes; an entry older than `NET_PARTNER_LOAD_MAX = 30 s` counts as done (a lost word never holds 33 ms for
    good). Both are called on the game thread (progress delivery).
  - `loading` in the frame becomes `join_speed::loading() || join_speed::in_load()`.
  - `unsettled(...)` gains `partner_loading: bool`, tested after `joining` and before the player-set walk; reason
    text `"another player is loading"`.
  - The `quick_net_tick` description: `"the game's network thread wakes every 8 ms instead of 33 ms once a session has settled; a join, this game's loads and another player's loads keep 33 ms (net_watch.rs)"`.
- An older partner never sends `KIND_LOADING` (then today's behaviour), and logs `flag_sync: unknown progress kind
  32` once per load of this game. The build warning already tells such a pair to update.

Log lines
- `net: the session's network thread (0x…) now sleeps 33 ms per tick (was 8 ms): another player is loading` (the
  existing line shape, new reason).
- `net: the session's network thread (0x…) now sleeps 33 ms per tick (was 8 ms): this game is loading` at step 18.
- `net: another player's load word is 30 s old; counted as done` (at most 20).

Tests (`net_watch::tests`, existing module)
- `settled_needs_ingame_two_players_no_load_no_join_and_their_characters`: updated for the new parameter, plus the
  case `(true, 6, 2, false, false, true, 1)` -> `Some("another player is loading")`.
- `a_partner_load_ends_with_its_word_or_after_30_s` (pure helper over a map and two instants).
- `join_speed::tests::the_load_starts_when_the_world_step_ends`: `in_load` over the step sequence
  `MAX, 0..=16, 17, 18, 19, 0` reads false, true x17, false, true, true, true.

Proof (next run)
- At the guest's death reload (01's scene): on the host, within 0.2 s of the guest's `now sleeps 33 ms ... a join or
  a reload is running`, `now sleeps 33 ms ... another player is loading`; 8 ms again about 10 s after the guest's
  load ends.
- At the host's own fast travel: `now sleeps 33 ms ... this game is loading` within 20 ms of `join_speed: load
  step 18`.

## 3. The grace repair line says "level now 0"

Today
- live: host 18:56:46.328 and 18:57:16.687, guest 18:56:46.678, 18:57:04.528 and 18:57:15.192: `solo_rules: grace
  71801 (entity 18001951) read lit but was missing from this game's grace list — lit the game's own way (level now 0,
  ...)`. The level reads 2 about 3 s later (host `grace level (...) -> 2` at 18:56:49; guest at 18:57:01).
- static: `grace_repair_after` (`solo_rules.rs` ~1083) restores the touch request word and reads
  `grace_list_level(entity)` in the same call. The game lights the grace from that request on a later frame, so the
  read is always too early.

Change
- The line says what is true at that moment: `... — the game's own touch was requested (the level is read again in 3 s, lobby ...)`.
- `grace_repair_after` pushes `(entity, flag, Instant::now())` into a small list (at most 8; the oldest dropped).
  `solo_rules::tick` reads `grace_list_level(entity)` once 3 s have passed and logs
  `solo_rules: grace {flag} (entity {entity}) level {n} 3 s after the repair` (counted in the same 200-line cap).
  `{n} == 0` then means the repair did not take.

Test: `a_repair_is_read_back_once_after_3_s` (pure list helper: due entries come out once, in order).

## 4. The status dump's `coop = off` text

Today
- live: the guest's dump after going home reads `coop = off (no co-op password, or discovery disabled)` although
  the password is set and discovery ran.
- static: `coop.rs status_line()` maps `Phase::Off` to that text, and `leave()` sets `Phase::Off` at every leave.
  A password that is too short stops the game at start (`guard.rs`), so "no co-op password" cannot be the reason
  in a running game.

Change
- `Phase::Off` reads `off (no session started yet)` until the first connection attempt of this process
  (`ATTEMPTED`), then `off (no session running; the last one ended)`. A pure `fn off_text(attempted: bool) ->
  &'static str` with a test (`the_off_text_follows_the_first_attempt`).

## 5. The pad picture probe and the Controller Settings dialog

Today
- live: `pad_glyphs: pad picture probe: PadSettingDialog built: PS4 no, PS5 no, XboxOne no, Scarlette no`
  (18:50:51.332). The Key Bindings dialog reads `yes` for its PS4 / PS5 / Win64 pictures (18:51:04.338). Spec 06 of
  2026-12-04 read the Controller Settings result as "the probe is wrong", because the Xbox picture surely exists.
- static (read-only, 2026-12-05): the dialog's constructor (`0x1409692E0`) looks up five nodes by name, in order
  `PS4`, `PS5`, `XboxOne`, `Scarlette`, `Win64`. The first four go to the node show/hide call `0x140734640` with
  "hide" (the probe's four sites). The fifth, `Win64`, goes to a different function, `0x1409476D0`. In
  `0x140734640` the inner function (the probe's hook, `0x140D87970`) is reached only when the looked-up value is a
  display object (type at `+0x20`, masked `0x8F`, at least 2). The Key Bindings dialog uses the same lookup and the
  same call, and reads `yes`, so the hook works.
- So "no" means: the PC layout of Controller Settings has no display node with that name (high confidence on the
  mechanism). Its PC picture is the `Win64` node, set up by `0x1409476D0` (inferred from the name and the call; the
  function was not read). The probe was right; the reading of it was wrong.

Change
- The Controller Settings line says what "no" means: `pad_glyphs: pad picture probe: PadSettingDialog built: PS4 no, PS5 no, XboxOne no, Scarlette no (no = not a picture in this PC layout; its PC picture is the Win64 node, set up by 0x1409476D0 and not probed)`.
- At install, `install_probe` checks in the image that the lookup after the fourth site loads the name `Win64`
  (the `lea r8` at `0x1409693EF`) and that the next call target is `0x1409476D0`, with the same kind of check as
  `probe_site_ok`. If either differs, the bracket says `(no = not a picture in this layout)` only.
- `docs/PORT-2.7.2.0.md`: one sentence in item 95's entry (or a new item): stage 2 of the PlayStation icons has no
  PlayStation picture node to show in the PC Controller Settings dialog; the Key Bindings dialog has them.
- README tells the owner: the Controller Settings picture cannot be switched to a PlayStation pad from the game's
  own nodes; Key Bindings can.

Test: `probe_line` for the Controller Settings case with all four bits clear produces the exact new text (an
existing test in `pad_glyphs::tests` gets the new bracket).

## 6. The guest's forwarded log: a sample, not a stop

Today
- The sweep read the forwarded file's last record, `[ 1754] ... net: +26923 ms sent 0x18 ...`, as about 18:54:12
  (27 s into the session). That reading does not hold: `+26923 ms` counts from the start of a "net: every message
  logged for 20 s" window, not from the session start. Record 1713 of the same file is the guest's own
  `solo_feel: pass time: the guest asked for 10:30:00; sent to the host (#1)`, which the guest's log has at
  18:57:21.97. So the forwarded copy runs to the guest's leave at 18:57:27.
- static: forwarding is rate-limited on purpose. `unseamless-core/src/peer.rs` lets a client send a burst of 32
  lines (`LOG_FORWARD_BURST`) and then 8 per maintenance tick (`LOG_FORWARD_REFILL_PER_TICK`, one tick a second);
  `forward.rs` keeps at most 256 queued lines (`CAP`, oldest dropped). Over the 222 s link that allows about
  32 + 8 x 222 = 1808 lines; 1754 arrived, out of about 12,700 the guest logged in that time.
- Nothing in either file says that lines were left out: `Peer::dropped_logs()` is counted and never logged, and
  queue drops are not counted.

Change (log only)
- `forward.rs`: count queue drops (`push` finds the queue full) in an `AtomicU64`; `pub fn queue_drops() -> u64`.
- `coop.rs run_session`, for a forwarding client: every 60 s and once when the link ends,
  `coop: forwarded {sent} line(s) to the host so far; {limited} held back by the rate limit (8 a second), {dropped} dropped from the full queue — the host's copy is a sample, this log is complete`. The coop module's lines are not forwarded (the noise filter), so this line stays in the guest's log.
- `unseamless-core/src/diagnostics.rs` (`LogBundle::forwarded_artifacts`, the file header, ~line 320): one more
  header line, `sampled = yes: the guest sends at most 8 lines a second; its own log is complete`, placed after
  `records = ...` and before `privacy = ...` (the test `forwarded_artifacts_are_per_peer_ordered_and_scrubbed`
  checks that the privacy line directly precedes the begin marker).

Tests
- `diagnostics::tests`: the forwarded file header carries the `sampled` line.
- `forward` has no test module today; the counter is a plain atomic.

Proof: the guest's log has the `forwarded ... so far` lines; the host's forwarded file has the `sampled` header.

## Left out (noise or not a defect)

- The 555 ms host stall 6.9 s after the join: no mod line falls inside it; cause unknown. Not a defect of a known
  part; the frame-time lines will keep showing it.
- The temp-flag clear's limit of 56 after a followed reset: by design (2026-12-04 spec 02); not a defect.
- The first join's WaitReloadWait 1.2 s: a wait, not a stall; frames kept running.
- The host keeping the departed guest's P2P session until quit, the WARN lines (all known since build 16), the talk
  and rune line caps (02's `script_watch` handles the talk cap), the death debuff from the Scion fight (an owner
  decision in the README).
- Whether the guest's F10 press was meant (the code does not check Alt, Ctrl or Shift). Not raised by the owner.

## Implementation notes

Built 2026-12-05 (PORT item 100); NOT run in a game. Gates on the final code: `cargo test --offline --workspace`,
both clippy runs, `cargo build --offline --release`, `scripts/port/check-source.cjs` (exit 0, no failures), Cargo.lock
unchanged. Where the build differs from the text above:

- Item 1: the scan found no other raw id in `session_probe.rs` (every other id line already printed a tag or went
  through `privacy::word`). The MEMBER-RESET line uses the same helper (`identity_text`), so a zero identity reads
  `0 (none)` there too; its text is otherwise unchanged.
- Item 2: the word is sent on any advance that leaves step 17 (`leaves_world_step`), which is the 17 -> 18 advance in
  every load seen; the test checks it fires once over the step sequence. `in_load` is tested through its pure form
  `in_load_at(step)`. The partner-load map is emptied whenever this game is out of a session. Kind 32 was confirmed
  free (no `KIND_*` constant, dispatch arm or `report` literal uses it; the core protocol only names 1); one extra
  test pins it against the public kinds. Stamp `[defaults 2026-12-05d]` (c was the last one in the tree).
- Item 3: the read-back runs in the solo_rules tick's twice-a-second block, so the line comes 3.0-3.5 s after the
  repair. While this game loads (`loading()` or `in_load()`) it waits; out of a session the list is dropped with no
  line. `grace_list_level` is now also called from that tick (game thread, in the world), not only inside the grace
  check; the function takes only the entity id and is byte-checked before each call as before. A second test pins
  the eight-entry cap.
- Item 5: the install check verifies the two things named (the `lea r8` at `0x1409693EF` loads `Win64`, the call at
  `0x14096940E` goes to `0x1409476D0`); the lookup's own call between them is not checked. A failed check logs one
  info line and the bracket reads `(no = not a picture in this layout)`; the rest of the probe is unaffected.
  `probe_line` takes the check's result as a fifth argument. The PORT sentence is a "Third look" bullet in item 95.
  The plan README already tells the owner (its owner-decisions row on PlayStation pictures in Controller Settings);
  no other README was changed.
- Item 6: `forward::queue_drops()` counts for the whole process; the per-link note subtracts the count at the link's
  start. "Once when the link ends" is logged at the two exits a forwarding client has after forwarding starts (a
  Leave / superseded session, and the handshake timeout). The `sent` count is the lines `Peer::forward_log` let
  through on this link; `held back` is `Peer::dropped_logs()`. The forwarding note's text is in a pure helper
  (`forwarded_text`) with a test.

### Review fixes (2026-12-05)

Three reviewers (spec, safety, regress) read the build. Checked in the code, each finding was real:

- **The load words came unpaired when `show_players` was off** (spec and regress reviewers, the same finding).
  show_players' `KIND_LOADED` is sent only while its live switch is on (`show_players::frame` returns before the
  report); the step hook's `KIND_LOADING` was sent always. Fixed by pairing: the start word now goes out only while
  `show_players` is on (`join_speed::load_word_due`, test `the_load_word_goes_out_only_with_its_end_word`). Moving
  the end word above the switch was not chosen: that would change what `show_players` off does for the word's other
  receivers (horse re-send, grace map, spirit share), against the rule that a switch's "off" keeps today's
  behaviour. With `show_players` off in a player's game, its loads do not hold the partner's period (as in build 19).
- **A player who leaves mid-load never sends "finished"** (spec reviewer; inferred, not seen live). A session
  goodbye now ends its sender's load (`session_flow` calls `net_watch::partner_loaded` for every goodbye, also when
  the session_flow switch is off and the goodbye is otherwise dropped). For a leave with no goodbye (a crash), the
  30 s expiry still clears the entry, but the `30 s old; counted as done` line is written only when the sender is
  still in this game's session roster (`lost_load_words`, roster read only when a word expires; test
  `an_expired_load_word_of_a_player_who_left_logs_nothing`).
- **`grace_list_level` from the tick** (spec and safety reviewers). Confirmed read-only in the executable: the level
  function reads the grace manager `[0x143D61EE0]`; when it is null it reports an error, loads it again and reads
  `+0x88` with no second test, and the lookup `0x1401CAAD0` reads the database's list fields before its own test. A
  missing manager or database is therefore an access violation, which `catch_unwind` does not catch. Fixed for both
  callers: `grace_list_level` reads the manager and its database first (`grace_database_ready`, new data constant
  `GRACE_MANAGER_OFFSET`, two reads, no new hook or call) and returns None without calling when either is under
  0x10000; the read-back line then reads `level ? (no grace list in this game right now)`. The SAFETY comment names
  both callers and the guards the tick relies on (in a session, no load of this game). Test
  `the_level_is_read_only_with_the_grace_list_there`. Still open (needs a live run): whether quit to the title
  screen tears the grace manager down before the step hook leaves step 17; the guard covers it either way, unless
  the memory is freed but the pointers are left in place, which the reads cannot see.
