# 05 - Melina's first meeting and Torrent for both: probes only in build 21

Date: 2026-12-05. Game: ELDEN RING 2.7.2.0. All paths are relative to the repo root.
Nothing in this spec was built or run. Evidence is labelled **live**, **static** or **inferred** as in 01.
Logs: as in 01 (H = host, G = the guest's full log).

Sources: the P5 judge (two investigators, one judge; the judge decoded event 950's dump in the guest log;
no disassembly was possible in that pass), and the owner's rules: a guest must be able to do by hand everything the
host can; NPC dialogue and cutscenes play for the guest too, only the host skips; Melina's Torrent offer is the
first shared-progress case (both players get Torrent).

Why no behaviour change: the judge's fix depends on four static questions and two live ones that this run could
not answer (the guest left before the host accepted Torrent). Every Melina path also ends on the guest's cutscene
end, which 01 fixes first. A guess here could spend 951 (which ends the event for good) without the whistle.

## Goal of this build

- Answer, in the next run's logs, the questions the fix needs: how the whistle is given on acceptance and which
  flags acceptance sets; who runs Melina's talk (the grace's talk on the player who sat, or her own talk script);
  how a guest's waiting cutscene event matches the host's cutscene message; event 950's steps after the cutscene;
  the event's verdicts at each restart.
- Answer the static questions read-only (dumpbin first).
- No change to what either player sees.

## What is true today

Event 950 (live; the judge's own decode of the dump at G:5699-5703)
- It ends at once if flag 951 is on.
- It needs all of: "is this my world" (bank 3 id 26); flag 9000 (resting) AND player 10000 within 2 m of one of
  eight graces; and the counter 955 condition (Gatefront and the second grace need no counter).
- It waits for that, or for 3 s after it (re)starts, and ends if the condition failed.
- If it passes: it sets 9001, 951, 953 and 9021, plays cutscene 6042000N to player 10000 with method 16,
  short-warps the player, then sets the camera.
- On a Client, "is this my world" is 0 (G:5698; it was 1 before the session, G:1725). Event 950 is on none of
  `solo_feel`'s own-world lists (`own_world_event`, solo_feel.rs around line 487), so `log_my_world`
  (solo_rules.rs around line 883) keeps the game's answer.

What happened at Gatefront (live)
- The guest sat at G 32.39 (Talk set 4698, 9000, 9020), 0.99 m from the grace (G:19749-19759). `gate_rest_wait`
  cancelled its own reset and asked the host (#4).
- The host reset "a guest rested" at H 27.76 while its own 9000 was off (H:20187); the host's 950 checks the
  host's own player and 9000, so it ended.
- The guest followed that reset at G 35.65 (G:19865); its 950 restarted while it was still resting (9000 went off
  at G 38.40, G:20084) and failed only on "my world".
- The host sat at H 33.095 and reset at 33.847 (H:20346/20356); 950 passed: 9001, 951, 953, 9021 at
  34.095-34.125, a play with method 16, a 0x68 for (950, 60420005) (H:20409, 20433-20438). The guest was pulled in
  by the direct-play path (edx=0, G:20104).
- At the scene's end on the host: 950 turned 9001 off (Emevd 47.636); then 4653 and 4651 came from Talk (47.654);
  950 turned 9021 off (47.655), and 530 off / 532 on, 551 on / 552 off (H:20615-20621). So Melina's offer runs in a
  talk script that was already running on the player who sat, or in her own talk script. The host accepted (4681,
  Talk) at 04:46:06 (H:20758), about 13 s after the guest had left.

Two more defects (live + static)
- 951 and 953 were set 0.28 s after the host's reset; flag_sync's `LOAD_SETTLE` (Emevd story flags within 10 s of a
  reset count as setup) kept them from the guest (flag_sync.rs around lines 211-237, 306-308, 355-365).
- The conversation flags 4651-4653 were applied on the guest as story flags; the host cleared them at 04:46:09.

New finding (judge): the 9000 window
- In guest rests #2 and #3 at The First Step (grace 1 of event 950), the guest's 9000 went off 2.6 s after sitting,
  before the follow reset (04:41:57.3 vs 04:41:59.3). Even with "my world" forced, a quick rest misses the event's
  window: the guest's 950 only restarts at the follow reset, after the host's round trip.

Already in the code that matters (static)
- `flag_sync::gate_give_item` returns before logging anything outside a session (line 654). In a session, a give by
  talk command 52 (`RET_TALK_GIVE_DIRECT`) with `npc_item_gifts` on is already copied to the other player ("an
  NPC's conversation gave item ... sending a copy"). If Melina's whistle is given that way, the guest would
  already get goods 130 on the host's acceptance, without 951/953: unknown until the probe shows the give path.
- The env 56 one-talker rule (solo_rules.rs around lines 972-993) exists; it did not fire at 04:45.

## Decisions

- Probes only, behind one switch, `melina_watch`, each capped. No game call, no write.
- The static questions are answered read-only with dumpbin, which is already on this PC (the black-screen judge
  used it); output only in the scratchpad, results in words in PORT item 105. Anything else (capstone, Ghidra with
  JDK 21) is asked of the owner first.
- The later fix's direction is written down below so the probes collect exactly what it needs.

## Changes

Source files use CRLF and are not rustfmt-clean: match the surrounding style.

### `crates/unseamless-coop/src/solo_rules.rs`

- Append `MelinaWatch` (index 120) at the END of `enum Live`, after 04's switch.
- `LIVE_NAMES`: `("melina_watch", "log only: item gives with their caller (also out of a session), the cutscene event instruction's arguments and the guest's wait slot, event 950's verdicts at each restart and its flags at its cutscene, the talk script behind Melina's flags (flag_sync.rs, cutscene_watch.rs, door_watch.rs, talk_sync.rs, solo_rules.rs)")`.
- `LIVE_ON` true. `LIVE_FILE_STAMP` -> `"[defaults 2026-12-05i]"`. `pub fn live_melina_watch()`.
- Story-rest verdicts: a `STORY_REST_WATCH: [u32; 1] = [950]` list. For each listed event, every restart's verdicts
  (my world, the 9000 test, each grace's distance test, the counter) are logged once per reset generation, not only
  on a change. At most 100 lines a game.

### `crates/unseamless-coop/src/flag_sync.rs`

- `gate_give_item`: with `melina_watch`, every give is logged before the session check: category, id, quantity,
  caller rva, lobby. At most 300 lines a game. Nothing else changes.
- On any cutscene message for event 950 (the host's send, the guest's 0x68 read or play request): this game's
  9000, 9001, 9021, 951, 953 (via `flag_value`), once per message.

### `crates/unseamless-coop/src/cutscene_watch.rs`

- `CUTSCENE_EVENT_OFFSET = 0x140573960` (the bank-2002 instruction handler), `CUTSCENE_EVENT_PROLOGUE` = its first 13
  bytes (read 2026-12-05 with peek.cjs). A log-only jmp-back hook on both games: the event id, the instruction's
  raw argument bytes (the same block door_watch decodes; cutscene id, method, target once the static probe below
  names them), the lobby. At most 100 lines a game.
- On the guest, around each 0x68 read from the host (net_trace's read hook calls in): the wait slot
  `[0x143D6EC60]+0xE0` before and after, and whether a waiting cutscene event was present.

### `crates/unseamless-coop/src/door_watch.rs`

- Event 950's dump continues past instruction 80, to its end (its steps after the cutscene, up to 9021 off).

### `crates/unseamless-coop/src/talk_sync.rs`

- When flag 4651, 4653 or 4681 is set by Talk (flag_sync tells talk_sync through a small call), the talk scripts
  with an active instance this frame are logged: ESD id, map block, whether it is the grace's talk or an NPC's, the
  base talk id and line. At most 20 lines a game.

### `docs/PORT-2.7.2.0.md`

- Item 105: event 950 (its conditions and steps, in words), the 9000 window, the `LOAD_SETTLE` interaction, and the
  static answers below.

## Static probes (read-only, before the next run if possible)

(a) How the guest's bank-2002 wait matches a 0x68 (event id, cutscene id, the slot at `[0x143D6EC60]+0xE0`), and
    what happens when a 0x68 arrives before the guest's event waits.
(b) The arguments of the host's play `0x1405F4CD0` and of the `0x140CA39A0` send struct, and whether the mod's
    tick may call them.
(c) Whether the host's skip (0x39) and end (0x66) work for a host play that no event started.
(d) How the cutscene instruction handler `0x140573960` takes its arguments (so the probe line can name them).

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `melina_watch` | 120 | on | probe | none of the lines below; the cutscene event hook and the two condition test hooks log nothing. Off in the switch file when the game starts: those three hooks are not installed at all (build 20's code path); turned on later, they stay out until the next start (the other lines follow the switch at once) |

Stamp: `[defaults 2026-12-05i]`.

## Log lines

- `flag_sync: item give: category {c} id {id} x{q} (caller rva {r:#x}, lobby {l})` (melina_watch; at most 300)
- `solo_rules: story rest event {e}, reset generation {g}: my world {v}, resting (9000) {v}, near grace {i} {v} ..., counter {v} -> {passes | ends}` (at most 100; as built `{g}` = `L{load}.{world resets}.{restart}`, see the review fixes)
- `cutscene: event instruction (bank 2002) in event {e}: args {hex} (lobby {l})` (at most 100; as built also `cutscene {c} method {m}, target {t}`)
- `cutscene: 0x68 read: wait slot {a:#x} -> {b:#x}, a waiting event {yes|no}` (guest; at most 100)
- `flag_sync: cutscene message for event 950 — here 9000 {v} 9001 {v} 9021 {v} 951 {v} 953 {v}`
- `talk_sync: flag {f} set by Talk — active talk scripts: {esd} block {b:#x} ({grace|npc}) talk {base} line {l}; ...` (at most 20)
- door_watch's dump of event 950, complete.

## Failure paths

- A prologue mismatch on the cutscene event hook or on either condition test hook (`STORY_DISTANCE_TEST_PROLOGUE`,
  `STORY_VALUE_TEST_PROLOGUE`): that hook is not installed, one line says so; the other probes still run. Each check
  covers every byte its hook moves (20, 14 and 20 bytes).
- The two condition test hooks sit on tests every running event asks every frame. With the switch on at start they are
  installed; their body only reads (after the original) for event 950, and with the switch turned off later it is the
  trampoline and one switch load per test. With the switch off at start they are not installed.
- None of these lines changes the game; the worst case is log volume, which the caps bound.

## Tests

- `solo_rules::live_default_tests`: the switch at its name, after `spectate_at_death_end`, on.
- The verdict line's formatter and the cap counters as pure helpers, if the implementer adds any logic beyond a
  plain `log::info!`.

## The next run (after 01)

1. At Gatefront the HOST sits first; the scene plays on both, the host skips, the scene ends on both (01).
2. The host talks to Melina and ACCEPTS Torrent while the guest is still in the session, close by.
3. The logs then show: the give path of goods 130 (caller rva; whether flag_sync copied it to the guest), the
   acceptance flags (4681, 532, 551, others) and their setters, the talk script behind 4651/4653/4681, event 950's
   steps to its end on the host.
4. Check on the guest: does it now have the whistle? (If `npc_item_gifts` copied it, the guest has goods 130 but not
   951: its own world will still show Melina's first meeting later. Note it for the fix.)
5. Later, at another grace of event 950, the guest sits first: nothing new is expected; the verdict lines record
   each failing test.

## The fix's direction (NOT built; specified after the next run)

Rule (judge): the player who sits first starts the scene for both; the host stays the cutscene authority (its
0x68, only the host skips); the player who sat runs event 950's own steps (its own short warp, the camera,
Melina's talk and choice); the other player hears the talk (talk_sync) and, on acceptance, gets the outcome in its
own save.

- A. Host sits first: vanilla, as in build 20 (only 01 was missing).
- B. Guest sits first (a future switch `guest_rest_story`): the guest reports "rested at grace E, distance"; the
  host answers ready or busy (protocol 6, alive, not loading, no cutscene, no boss fight, its own 951 off, E one of
  950's graces with the condition the host's world needs); on ready, the guest's 950 gets "my world" = 1 and a
  held "rested at E" for its 9000 test until the follow reset plus 3 s (the 9000 window); the guest's waiting
  cutscene event asks the host, which plays and sends the 0x68 (at most once per 30 s); if no cutscene starts within
  8 s of the guest's 951, the guest clears 9001 and 9021 and asks for a reset. Gated on static probes (a)-(c). 01's
  reset deferral must be in place first (a guest-first scene comes right after a rest reset).
- C. Shared outcome (a future switch `melina_accept_share`): on acceptance (the goods-130 give from any caller, in a
  session), a bundle to the players present: goods 130 only if their count is 0, plus 951/953 and the acceptance
  flags the probe identifies; an explicit id list, exempt from `LOAD_SETTLE` and `story_choices` both ways; never
  951/953 alone; a refusal shares nothing; no late catch-up (item 85).
- D. 4651-4653, 4698, 9000/9020/9001/9021 listed as transient (the grace conversation's state is not shared).
- Rejected: investigator 2's host stand-in (forcing the host's flag and distance tests): the host is not resting, so
  its Melina talk is unproven while its 951 gets spent; the player who sat gets no talk; a guest action
  script-warps the host; three hooks on hot condition tests. Also rejected: listing 950 alone with no host answer
  (the guest would wait forever with 9001 on).
- If the host-side play cannot be made safe, the fallback (the guest plays alone, the host not pulled in) breaks
  host-only skip and is an owner decision (default: no).

## Not doing / still unknown

Not doing
- No behaviour change for Melina in build 21. After build 21 the guest still cannot start Melina's scene by sitting
  first, and still does not get Torrent from it, unless the existing gift copy already sends the whistle.

Still unknown (the probes and static questions above)
1. How the guest's bank-2002 wait matches a 0x68, and what an early 0x68 does. (Answered statically: PORT item 105 (a).)
2. The host play's and send's arguments, and whether the tick may call them. (Answered statically after the review:
   game thread only, singleton checked, outside a load and a map exit; not proven live.)
3. Whether skip and end work for a host play no event started. (Host side answered statically after the review: yes,
   they are the manager's; the guest's readers were not located; live build 20: a guest direct play followed the skip.)
4. Which talk script starts Melina's offer, and whether it needs the talker to be resting.
5. How goods 130 is given on acceptance, and which permanent flags acceptance sets (532 was learned as transient in
   this run).
6. Whether vanilla offers Torrent again after 951 without an acceptance (a decline path). This decides whether
   sharing 951 alone could lock a player out.
7. Event 950's steps after instruction 80.
8. Whether the guest's flag 201 (see 02) is read by Melina's grace talk (the 02 script line covers map scripts only).

## Implementation notes

Built 2026-12-05 (PORT item 105, switch `melina_watch` at index 120, stamp `[defaults 2026-12-05i]`, 121 switches);
NOT run in a game. Snapshot before the edits: the scratchpad's `impl/snap6-melina/` (crates and scripts). Gates: cargo
test --workspace, both clippy runs with `-D warnings`, the release build, check-source (exit 0, no failures; the three
new guards `CUTSCENE_EVENT_PROLOGUE`, `STORY_DISTANCE_TEST_PROLOGUE`, `STORY_VALUE_TEST_PROLOGUE` match), Cargo.lock
unchanged.

Static answers (dumpbin, read-only, output only in the scratchpad; in words in PORT item 105): (a) and (d) answered; (b)
the send's struct and the direct play's arguments named, "may the tick call them" NOT answered; (c) NOT answered. (b)
and (c) were answered after the review (below).
Main finding for (a): the guest's consumer `0x14058A4B0` matches a 0x68 to the stored wait by event id and the event's
+0x38 key (not the cutscene id); an early 0x68 for an event that runs but has not reached its wait stays queued (tried
every frame); a 0x68 for no running event plays directly; a 0x68 that meets another event's stored wait is dropped.

Where the code differed from the spec, or the spec left it open (the code's facts win):
1. Verdicts: no hook existed on the distance and counter tests. Two log-only wrappers were added in solo_rules.rs
   (`CS::EcTestDistance` `0x14057B770`, `CS::EcTestEventValue` `0x14057D0D0`; both read only for event 950 by the asking
   event's vtable and id; the group evaluator `0x1405835D0` passes the event in r8 to every test). The flag test (3[0],
   9000) is NOT hooked (it runs for every flag test of every event): flag 9000 is read with the game's getter inside the
   existing "is my world" log, in the same evaluation pass.
2. "Once per reset generation, not only on a change": every generation's first answers are written, then every change
   inside it (the moment a test flips is what the fix needs), from the per-frame tick (never inside a test), at most
   100 a game. A generation is (load number, world resets this mod ran or followed: rests in a session); a solo rest's
   own game reset is not counted (its changes are still written).
3. "near grace {i}": i is the group 1-8, by a table of event 950's eight grace entities (from build 20's dump); any
   other distance target is written as `near entity {id}`. The outcome is the Kleene AND of group 14 (`passes`,
   `ends (unless a test changes inside its 3 s wait)`, or `unknown (a test it needs was not asked yet)`).
4. The 0x68 read line is written once per read: when the wait slot next changes, or 3 s later (the "after"). It
   carries the message's event, key and cutscene, the slot before and after, "a waiting event" = the slot's argument
   copy (+0xF0) set at the read, and the consumer's static outcome. The event lists are not walked (no extra reads on
   the read path), so whether the message's event runs on the guest is inferred from the bank-2002 lines.
5. The event 950 flag line: triggered by the host's 0x68 send, the guest's 0x68 read and event 950's bank-2002
   instruction (both games). Not by the direct play request: its registers carry no event id. Format: `({why})` at the
   end; cap 60 (the spec gave none).
6. The give line runs before the "our own copy" check and marks this mod's own copies (`; this mod's own copy`).
7. The Talk flag line runs only in a session (flag_sync's flag log returns out of a session). "grace" = the script's
   talk instance asked env 37 or 38 in this load (solo_rules' talk question log, also session only); "updating now"
   marks the script whose update began last (a Talk flag is set from inside a talk script's update). The scripts'
   values are recorded at each update (kept 250 ms); no pointer is read later.
8. door_watch: event 950's limit is 400 instructions (not 600, so its header line `dumped to its end` differs from the
   start-up scripts'); with the switch off it keeps build 20's 80.
9. The bank-2002 line also names the instruction index, the argument length, the cutscene id and method (the first two
   argument words) and the event's slot and key.

### Review fixes (2026-12-06)

Seven review findings (spec lens 6, safety lens 1), each checked in the code first; all seven were real. Fixed, built
and gated; NOT run in a game. Snapshot of the files before these fixes: the scratchpad's `fix05b/before/`.

1. **Two flag lines per host message (real).** The bank-2002 hook fires on entry and the handler's lobby-3 path then
   calls the play and the send `0x140CA39A0` in the same call (`0x140573A12`, `0x140573A4B`). Fix: `flag_sync::
   melina_line_due` (pure): a line with the same values as the last one written less than `MELINA_SAME_MESSAGE` (1 s)
   ago is the same message seen by another hook and is not written; a changed value always is. On the host the
   instruction hook writes the line (`(event 950's cutscene instruction (bank 2002))`), the play and the send add
   none. Test `flag_sync::melina_watch_tests::one_message_writes_one_flag_line`.
2. **No flag line at the direct play (real).** The play's rcx block starts with the cutscene id (both callers: the
   bank's play passes its stack copy of the first argument word; the guest's consumer passes the message's id). Fix:
   `cutscene_watch::log_play` calls `melina_flags_line("the play request")` for cutscene ids 60420000-60420007
   (`MELINA_CUTSCENES`). With fix 1 it adds a line only when a flag changed since the read (or the read was over 1 s
   earlier). This replaces note 5's "Not by the direct play request".
3. **A game's own reset started no generation (real).** Fix: `StoryRest` keeps the time of the event's last test; a test
   after `STORY_RESTART_GAP` (1 s) without one is a restart inside the generation (while the event waits its tests run
   every frame; after it ends or passes none run until something restarts it). The generation reads
   `L{load}.{world resets}.{restart}`. A hitch over 1 s inside the 3 s wait would write one extra line (harmless). Test
   `solo_rules::story_rest_tests::a_restart_the_mod_did_not_run_is_a_new_generation`.
4. **The condition test hooks: not in the switch table, always installed, short checks (real).** ilhook moves whole
   instructions up to at least 14 bytes; the distance test's check covered 9 (the call rel32 at `0x14057B779` was not
   compared). Fixes: `STORY_DISTANCE_TEST_PROLOGUE` 14 bytes (with that call), `CUTSCENE_EVENT_PROLOGUE` 20 bytes (its
   moved bytes end with a rip-relative load; the value test's 20 already covered its 15). `solo_rules::
   melina_watch_off_at_start` reads the switch file once at install (`live_file_value`, pure: this build's stamp
   needed, the last line wins as in `live_poll`); off -> the two test hooks and the event instruction hook are not
   installed, one line each. After start the switch is read every ~2 s as before. The switch table and Failure paths
   above say what off means. Test `solo_rules::
   live_default_tests::the_switch_file_is_read_for_one_switch_at_start`.
5. **The talk script list could lose the active one (real).** `talk_sync::recent_put` now keeps active scripts only: an
   inactive update only takes its own script's entry out, so no number of inactive updates pushes an active one out.
   Test `talk_sync::melina_watch_tests::inactive_updates_never_push_out_an_active_script`.
6. **Static (b) and (c) open; the target word not named (real).** (b) and (c) answered read-only (PORT item 105; in
   words below). The bank-2002 line now names `target {third word}` when there are 12 argument bytes or more (event
   950: 10000). Test `the_event_instruction_line_names_the_cutscene_and_method` (extended).
7. **Up to five OS memory questions per cutscene instruction (real).** Static check of `0x140573960`: on every lobby
   path the handler reads `[r8+0xD8]`, `[r8+0xD0]`, the instruction's +4 (and +8 or +0x10), the event's +0x30/+0x38, and
   with `[r8+0xD8]` null calls `0x140CE3A30`, which reads `[[r8+0xC8]+8]` (null-checked) and that data's +0x78. Fix:
   `log_event_instruction` and `instruction_args` ask the OS nothing for the event, the instruction, the context or the
   data (the handler's own null checks are kept); the argument bytes on the script path are read only when
   `args_in_file` (pure) puts them inside the file's argument data (its header +0x70, the public EMEVD layout beside the
   +0x78 the game reads; inferred, not read from the exe); a substituted copy at `[event+0xD8]` is read when the last
   second's memory answers hold it (`readable_cached`), else after one question. At most one OS question per
   instruction, none on event 950's path. Test `instruction_arguments_are_read_only_inside_the_file`.

Static (b), answered read-only after the review: the play `0x1405F4CD0(rcx, edx, r8)` takes rcx = a block whose first
dword is the cutscene id, edx = the play's flags (the bank passes the method, the guest's direct play 0), r8 = a block
whose first dword is an entity id or 0 (not 0: it finds that character through `0x1405EF480` and adds it to the
request). It builds the request on its own stack, hands it to the cutscene manager (`[0x143D75AE8]`, `0x140A9E5B0` ->
`0x140AABAB0`: one allocation and an append to the manager's request list, +0xC0 with its count at +0xD0) and returns
whether it was taken. It takes no event: the event's side (`event+0xE8` = 1 and its wait through `0x140584B20`) is done
by the bank's play `0x140573C60` around the call. The send `0x140CA39A0(rdx = 16 bytes {event id, slot, key, cutscene
id})` walks the session manager's member entries (`[0x143D81560]` +0x78..+0x80, 0x100 apart), skips an entry whose byte
+0xEE is set, and sends type 0x68 (16 bytes) through the per-member send `0x140CB2130`. Neither takes a lock; each goes
to the game's "singleton missing" error path `0x141EBCD00` when its singleton is null. So the mod's tick may call
either on the game thread only (where it already runs the world reset `0x1405F48C0`), with that singleton checked
first, outside a load and a map exit; never from another thread. Not proven live.

Static (c), answered read-only after the review (host side): the skip and end messages are made by the cutscene
manager from the scene it plays, never from an event. At a scene's end (`0x140AAC064`-`0x140AAC154`) the host (session
check `0x1409FA8C0`: lobby word 3) sends 0x39 and then 0x66 to all (`0x140CB2450`), 4 bytes each: the cutscene id the
manager keeps at +0x148. The host's skip (`0x140A9E5D0` -> `0x140AABC90`, matched to the playing scene by cutscene id
`0x140AA7E70`) sends 0x39 with the scene's id (`0x140AAE094`). So a host play no event started sends the same skip and
end. Guest side: its 0x39 / 0x66 readers were not found by a type scan (not passed as a plain immediate); build 20's
guest scene was itself a direct play with no event (G:20104, edx 0) and it followed the host's skip (live). Whether its
end (0x66) closes such a scene is the build-20 black-screen case that 01 handles.
