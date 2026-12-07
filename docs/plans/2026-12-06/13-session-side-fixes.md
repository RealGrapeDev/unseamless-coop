# 13 - Side fixes the build 21 session showed

Date: 2026-12-06. Game: ELDEN RING 2.7.2.0. All paths are relative to the repo root.
Nothing in this spec was built or run. Evidence is labelled **live**, **static** or **inferred** as in 01.
Logs: as in 01, plus F1 / F2 = the guest's live-forwarded copies on the host,
`run/unseamless-coop/logs/unseamless_coop-forwarded-1796602075-21820-peer-k84fd21a4.log` (first visit) and
`...-forwarded-1796602075-21820-L2-peer-k84fd21a4.log` (after the rejoin).

Source: the sweep of both logs (build 21, DLL a9f3f862f54abdf5 on both games; exit 0x0 on both; no panics, no ERROR
lines, no failed hook or patch; host 6 WARN, guest 4 WARN, all expected). Its points 2 (stamina), 3 (Margit), 10
(grace) and 11 (Melina) belong to specs 05, 07, 12 and 06; its point 8 (the silent SpEffect cap) is in 05; its point 9
(long frames at a relayed talk start) is 07's probe 5. Each item says whether it is a behaviour change (its own
switch) or log only.

## 1. A Golden Seed gives the other player a free flask item (behaviour, switch `no_grace_gift_copy`) — the most
important side fix

Live
- Host, 00:31:10.183, at a grace: the grace menu took goods 10010 (Golden Seed, x-1) and gave goods 1001 x1 in the same
  call, caller rva 0xea9cf5 (H:39391-39394). The mod logged "an NPC's conversation gave item 1001 ... — sending a
  copy". The guest received it at G:41333-41334 ("this mod's own copy").
- The reverse too: the guest's seed (hand-in G:41550-41551, give G:41893-41894 "sending a copy"), received on the host
  at H:39869-39870.
- So each seed one player used gave the other an extra 1001 without a seed. By its id 1001 is a Flask of Crimson Tears
  item (not checked against the param table). A Sacred Tear upgrade very likely swaps flask items through the same
  call, which could hand over whole upgraded flasks.

Static: `flag_sync::gate_give_item` (about line 703) copies every give whose caller is the talk give
`RET_TALK_GIVE_DIRECT` (0xEA9CF5) with quantity > 0 when `npc_item_gifts` is on. The grace menu is a talk script that
uses the same give, so it looks like an NPC gift. The Melina judge found the grace talk is not seen by talk_sync's
update hook, so talk_sync's grace instance list (`note_grace_talk`, fed only by solo_rules' talk question log under
`melina_watch`) cannot be relied on alone.

Research before code (read-only; results in PORT item 119)
- R1: which goods a grace menu gives and takes: the flask upgrades (Golden Seed: charges; Sacred Tear: potency), the
  flask item ids per upgrade level (Crimson and Cerulean), the Wondrous Physick and its crystal tears, anything else
  in the grace menu that hands out goods.
- R2: what identifies the grace's talk at the give: the talk script that runs the give command (its ESD id, reachable
  from the executor frame or from the talk instance that is current at that moment); the graces' ESD ids.
- R3: whether any base-game NPC conversation gives one of R1's goods (if one does, the goods guard must not block it).

Change (`flag_sync.rs`, with `no_grace_gift_copy` on)
- A talk give is not copied when the running talk script is a grace's (R2), or, as a second guard, when the goods id
  is one of R1's grace goods (unless R3 found an NPC that gives it).
- A pure `gift_copy(caller, qty, goods_id, grace_talk: Option<bool>, grace_goods: &[i32]) -> Copy { Send, NotGrace,
  HandIn, Other }`.
- Log: `flag_sync: the grace menu gave item {id} (x{q}) — not copied (each player upgrades their own flasks)`.
- Off: build 21 (copies).

Tests: `a_grace_menu_give_is_not_copied`, `an_npc_gift_is_still_copied`, `a_hand_in_is_never_copied` (pure helper).

Not doing: no repair of test 7's extra items (one 1001 each way; the owner may drop them by hand if he wants).

## 2. The OS memory checks cost 6-10 ms each on the game thread (behaviour, switch `os_check_budget`)

Live: `door_watch` counters: guest 960 asked of the OS, 9,301 ms in all (G:46319, 00:35:21), host 768 / 4,611 ms
(H:45437): about 9.7 ms per check on the guest and 6.0 ms on the host, on the asking thread (the game thread for the
probes). About one check per 1.6 s on the guest: likely a dropped frame each time; one plausible part of the guest
"moving in 30fps" (spec 04's B4 measures our frame share).

Static: `door_watch::readable` (about line 305) answers from the last second's regions when it can, else asks the OS
(`VirtualQuery`). `Known` caches an answer per pointer per load. Callers: door_watch's event dumps, cutscene_watch's
end-wait probe and argument reader, boss_rules' camera checks (`spectate_camera_guard`, a behaviour), and others.

Change (`door_watch.rs`, with `os_check_budget` on)
- At most one OS question per 0.5 s per process (`OS_ASK_GAP`). An ask over budget is answered "not known now":
  `readable_now(addr, len) -> Option<bool>` returns None; `readable()` keeps its signature (None -> false) for the
  probe callers (a probe skips its line).
- `Known::check` takes an asker returning `Option<bool>` and does not cache None (the link stays unset, so the next
  frame asks again). Behaviour callers through `Known` (the camera guard) are thus delayed by at most a few frames per
  load, never refused for the load.
- Attribution: `readable` gets `#[track_caller]`; the counts and milliseconds per caller location go into a small
  table (try_lock); the existing "memory checks so far" line names the top 5 callers.
- Off: build 21 (ask whenever the cache misses).

Tests: `an_ask_over_budget_is_unknown_not_false` (pure budget step), `known_does_not_cache_unknown`.

## 3. The forwarded guest log is still mostly noise, and loses its first records at a rejoin (log forward, under the
existing `forward_priority`)

Live
- F1: 3,208 records with no gaps; F2: 2,765 records starting at record 33 (records 1-32, the rejoin's first lines,
  never reached the host). Records carry the guest's time (build 21 works).
- The guest forwarded 3,208 / held back 10,394 / dropped 945 lines in its first visit, 2,797 / 11,930 / 419 in the
  second: the host got about 12 % of the guest's 48,880 lines.
- Still forwarded: per-message lines starting `net: +` (F1 956, 750 of them side channel; F2 1,003): `forward.rs`
  `DROPPED_STARTS` (about line 163) has `net: messages `, `net: side channel `, `net: peer-` but not `net: +`; the 30 s
  diagnostic block every time (1,755 of F1's 4,962 lines are its continuation lines); "SpEffect 11826 applied ..." 270
  records in F1; "'character type 1' condition read ..." 364 in F2.

Change (`forward.rs`, with `forward_priority` on)
- `net: +` joins `DROPPED_STARTS`.
- The 30 s diagnostic block is forwarded once per session (the first); later blocks stay in the guest's own log.
- A line whose text (numbers masked) repeats within 10 s is forwarded once, then one `(repeated N times)` line.
- Up to 64 records are held until the side channel to the host is up, then sent first (research before code: confirm
  from the forward code why records 1-32 were lost at the rejoin; if the cause is different, fix that cause instead and
  record it).
- `forward_rank` tests gain the three new rules.

## 4. The grace "repair" never takes (log only)

Live: every "grace N read lit but was missing from this game's grace list — the game's own touch was requested" is
followed 3 s later by "level 0 3 s after the repair": host 6 times (graces 71800, 71801, 76101), guest 4 times
(H:8616/8635, H:9572/9847, H:11466/11537, H:14061-14062/14536-14537, H:18288/18313; G:9686/9708, G:11636/11700,
G:14039-14040/14649-14650).

Static (grace judge): the grace level a talk script sees (env 38) is the DB item's +0x12, written only by
`0x1401CA490` from check_condition. So "level 0" may be the wrong read, or the repair does nothing.

Change (`solo_rules.rs` `grace_repair_after`, about line 1549, under the existing `grace_list_repair`): the 3 s line
also reads the DB item's +0x10 / +0x11 / +0x12 and whether the grace is in this game's list now, and says `repair
took` or `repair did not take`. No behaviour change; a fix follows once the line shows which.

## 5. A guest kill that gave the host no runes right after a host rest (log only)

Live: the guest got +1039 runes (with the flask-refill flag 710630) at G 00:17:40.039 (G:19091-19094, = host
00:17:27); the host set the enemy's flag 1041370340 at the same moment (H:18868) but logged no rune gain. The host had
rested 1.2 s before (H:18620), resetting its world under the fight; the guest followed that reset 0.6 s after the kill
(G:19107).

Change (under `net_watch`): when an enemy's death flag arrives from the other game and this game gains no runes within
1 s, one line with the enemy flag, the runes the other game reported if known, and the seconds since this game's last
world reset (at most 50 a session). Whether a guest's kill should give the host its share, and whether a host rest
should reset the world while the guest fights, are questions for a later plan.

## 6. Leftovers (no change in build 22)

- Each world reset the guest follows still leaves 69-123 temp map flags over the 56-flag limit (G:11723 ... 41723);
  their ids are now logged (build 21). Open from build 20.
- "cutscene: skip requested (caller rva 0xafce38: the game's map exit, not a player)" at every map exit: cosmetic.
- The host's messages are also logged as sent to its own id (3,644 sends): the game's own send loop; cosmetic.
- The guest's "'character type 1' condition" hook runs about 8,300 times a second (#4,650,000 by G 00:35:12): known
  and accepted.
- Five "the death sequence started while this player is alive (another player's death) — left to the game" lines in
  one frame at H 00:34:59.700 (H:42592-42604): harmless as logged.
- Network: period switching, ping (median 79 ms) and the link were as designed; privacy clean (no 17-digit id, no
  profile path in H, G, F1 or F2).

## Live switches

Appended after spec 12's `leave_watch`. `LIVE_FILE_STAMP` -> `"[defaults 2026-12-06l]"`.

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `no_grace_gift_copy` | 141 | on | behaviour | a grace menu give is copied like an NPC gift (build 21) |
| `os_check_budget` | 142 | on | behaviour | the OS is asked whenever the region cache misses (build 21) |

`LIVE_NAMES`:
- `("no_grace_gift_copy", "an item the grace menu gives (a flask upgrade) is not copied to the other player as if an NPC gave it (flag_sync.rs)")`
- `("os_check_budget", "this mod asks the OS about memory at most twice a second; a probe that would have to ask more skips its line (door_watch.rs)")`

Items 3-5 add no switch (`forward_priority` 122, `grace_list_repair` 87, `net_watch` 21).

## Tests

- The pure helpers named in items 1 and 2; `forward_rank` cases for item 3.
- `solo_rules::live_default_tests`: both switches at 141 / 142, on; the table has 143 entries; the stamp is
  `[defaults 2026-12-06l]`.

## One-run proof

- 1: a Golden Seed used at a grace by each player: `not copied` on the user's game, nothing received on the other.
- 2: the `memory checks so far` lines show at most about 2 asks a second and name their callers; the slow-frame lines
  (spec 04 B4) show fewer of our frames over 4 ms.
- 3: F has no `net: +` lines, one diagnostic block, repeat lines folded, and the rejoin's first records.
- 4: the repair lines say took / did not take with the DB item fields.
- 5: any unshared kill names its world-reset age.

## PORT item

- Item 119: the grace menu's gives (R1-R3), the OS check budget, the forward rules, the repair read, the kill-share line.

## Not doing / still unknown

- Whether a guest's kill should share runes with the host (vanilla co-op does), and whether a host rest should wait
  while the guest fights.
- Which goods the grace menu hands out (R1) and whether any NPC gives the same goods (R3).

## Implementation notes

Built 2026-12-06 in the par22 sweep copy; nothing was run in a game. PORT item 119 (placed after 108; the README's
number: the first cut wrote the batch instruction's computed "NaN", which the review flagged).

Deviations (the code's facts won):
- Switches: this copy had 124 entries (`revive_players` last at 123), so `no_grace_gift_copy` is index 124 and
  `os_check_budget` 125, the table has 126 entries and `LIVE_FILE_STAMP` is `[defaults 2026-12-06b]` (the batch's
  instruction), not 141 / 142 / 143 / `06l`. The table-end and stamp checks moved from
  `revive_players_sits_after_forward_priority` to the new `grace_gift_and_os_budget_sit_after_revive_players`.
- Item 1, R2: the give cannot see the running talk (the executor's command function `0x140EA87F0` reuses the register
  that held the executor before it calls the give), so a new jump-back hook at that function's entry
  (`TALK_EVENT_RUN_PROLOGUE`, 18 bytes) keeps the executor in a thread-local; the give checks its vtable
  (`CS::CSEzStateTalkEvent`, `0x142C050C8`) and reads its ESD id (+0x18). The grace ESD ids are learned from
  solo_rules' talk question hook (a script asking env 37 / 38; env +0x10 = the ESD id), in a session, whatever
  `melina_watch` says. New file `flag_sync/grace_gift.rs`.
- Item 1, R1 / R3: the grace goods are inferred from their ids (Crimson 1000-1025, Cerulean 1050-1075, Wondrous Physick
  250-251; only 1001 seen live), not checked in the param table; no NPC was found to give them, but the talk scripts were
  not searched. `gift_copy` takes them as inclusive ranges (`&[(i32, i32)]`) and `goods_id` -1 for another category.
- Item 1, addition: a grace give is decided before the hand-in rule, so the grace's seed take (qty < 0) is also
  `NotGrace`: it is not logged as an NPC hand-in and not passed to `handins::handed_in` (which could otherwise learn the
  Golden Seed as an NPC's hand-in item and make the other players hand theirs in).
- Item 2: `Known::check` keeps its `bool` asker; its asks are exempt from the budget instead (a thread-local set around
  the ask): a pointer is asked once per load there, and a budget refusal would have been kept for the load. Test
  `known_asks_are_never_budgeted` replaces `known_does_not_cache_unknown`. Added `readable_always` (build 21, no budget)
  for the callers whose answer decides behaviour (`instruction_ids` / `current_index` for solo_feel's boss fog rules,
  spirit_share's create guard, the grace give) and the probes with their own budget (wall_watch's walk, objact_watch's
  node walk). `readable_now` had no caller in the first cut (the review gave it objact_watch's array check).
- Item 3: the records were lost because the guest drained from the session's start while the host drops `Log` records
  of a peer it has not linked yet (it links the guest when the guest's proof arrives), not because of the side channel
  being down. Fix: the queue is held until this game has had the host's proof for 1 s; while held, a full queue drops new
  ordinary lines and keeps its first ones (the existing 256-record queue, no separate 64-record buffer). The periodic
  diagnostic block is forwarded once per link (each rejoin writes its own forwarded file). Masking: digit runs and the
  hex characters right after them. The `(repeated N times)` line goes out at the first drain after the 10 s window.
- Item 5: the flag does not "arrive" from the other game: the host's own event script (90005300) sets it when the guest's
  kill reaches it. So the line is for an enemy death event (seed 90005300, inferred; others learned from a flag set
  within 0.2 s after this game's kill runes) turning a map-block flag on here with no kill runes on this game within 1 s.
  The other game's runes are not known here (no new message: build 21 peers are not affected). The event id is read from
  the region cache, or from the OS only under `os_check_budget` (first cut; the review made it cache only).
- Item 4 as specified; "took" = the grace is in this game's list with +0x10 (list level) above 0.

Review fixes (2026-12-06, second pass; each checked in the code first; built and unit-tested only):
- Item 2, `dump_event` (real): its key went into `DUMPED` before the budgeted checks, so a refused ask lost that event's
  dump for the session (and a refused argument ask wrote empty `()`). `dump_event` now uses `readable_always` (build 21):
  it is once per (event, block), 600 a session at most, and two of its three callers are one-shot (door_watch's new key,
  solo_feel's forced events), so a retry would not come. Same for solo_feel's install-time `geom_mode_line`.
- Item 2, objact_watch's entry-array check (real; found by two reviewers): a refusal was kept as "not readable" for the
  load. It now uses `readable_now`; an unknown answer keeps nothing (`keep_array_answer`), the next walk asks again,
  and the load's summary waits for it. Test `an_ask_over_the_budget_is_asked_again_on_the_next_walk`. `readable_now`
  has a caller now (no `allow(dead_code)`).
- Item 2, the switch text and the proof (real): the text now says the log probes are limited and the behaviour,
  once-a-load and once-a-session checks are not; the `memory checks so far` line counts the asks made outside the
  budget, so the budgeted rate is (asked - outside) per second.
- Item 3, the hold (real): a high line still evicted a held first record. `enqueue` (pure, out of `push`) drops every
  new record while held and full. Test `a_held_queue_keeps_its_first_records`.
- Item 3, folding (real, a judgement): flag and load lines differ only by the ids the logs are aligned by; the
  flag_sync and world_load modules are not folded (`FOLD_EXEMPT_MODULES`); the noise lines the spec names (SpEffect,
  'character type 1', solo_rules) still fold. Test `flag_and_load_lines_are_not_folded`. The owner may want these
  folded too: one array entry each.
- Item 5 (real; two findings): `event_flag_event` asked the OS inside the game's flag write under the budget. It reads
  the region cache only now, whatever the switch; a flag whose event was not read is counted and said in one line at
  most once a minute (30 lines). Test `a_flag_whose_event_was_not_read_is_counted`.
- Item 1, the grace ESD learned only in a session (real): a solo Golden Seed before the first session went to the
  hand-in learner. The talk question hook now learns the grace ESD outside a session too (with `no_grace_gift_copy`
  on; only the question id is read there, nothing else of the session path runs), and a talk take of a Golden Seed
  10010 (live) or Sacred Tear 10020 (inferred) is `NotGrace` while the goods guard is on (`GRACE_TAKES`). Test
  `a_seed_taken_before_the_grace_talk_is_known_is_not_a_hand_in`.
- Left open: R1 and R3 (the grace menu's goods, crystal tears included, against the param table; any NPC giving them,
  against the talk scripts) need the game's regulation params and talk ESDs unpacked, and no tool for that is on this
  PC (installing one needs the owner's OK); or a live run (a Sacred Tear and the physick at a grace: the new `grace
  menu gave/took` lines name the ids). The flask/physick ranges stay inferred; the goods guard matters only when the
  executor hook is missing or its vtable reads differently.

### Merge into the repo (2026-12-06)

Merged with specs 03-13 in spec order (static: built and unit-tested, NOT run in game). Final live switch indices:
`no_grace_gift_copy` 142, `os_check_budget` 143; stamp letter `l` (the file carries only the batch's last stamp,
`[defaults 2026-12-06m]`, 145 entries). PORT item 119. Switch test: `grace_gift_and_os_budget_sit_after_leave_watch`
(renamed from `..._after_revive_players`; adjacency to spec 12's `leave_watch`; the only test that pins the table's end:
144 entries, `os_check_budget` at 143 and last, stamp `[defaults 2026-12-06l]`; since spec 06's guest-first switch the end, 145 entries and stamp `[defaults 2026-12-06m]` are pinned by `melina_share_guest_first_sits_after_os_check_budget`); the table's end (145 entries) and the
stamp `[defaults 2026-12-06m]` are pinned only by spec 06's `melina_share_guest_first_sits_after_os_check_budget`. Conflict
with spec 12 in solo_rules.rs's talk question hook, resolved as spec 12's note says (`learn_grace` still gates the ESD
id outside a session). net_watch.rs: this spec's item 5 section follows spec 04's `game_step_took`; boss_rules.rs,
flag_sync.rs and objact_watch.rs merged without conflicts.


### Cross review of the merged build (2026-12-06)

Static: built and unit-tested, NOT run in game. The cross review of the merged build 22 reported the same three
interactions with spec 13's `os_check_budget` eight times (merge, interaction and safety lenses). All three are real:
with the switch on, `door_watch::readable` answers "no" for a question the shared budget refused (another probe asked
the OS within 0.5 s), and these callers kept that "no" or wrote a one-shot line with it. Spec 13's own review had fixed
the same pattern in its callers; these were built apart and not converted at the merge.

- Spec 06's grace talk poll (`GraceLinks`, talk_sync.rs): now `readable_now`; no answer = put off to the next poll,
  nothing kept. Test `a_question_the_shared_budget_refused_is_asked_on_the_next_poll`.
- Spec 03's horse_origin_probe (`State::can_read`, horse_watch.rs): now `readable_always` (its own limit of 2 questions
  a load key is the bound, as for wall_watch's and objact_watch's walks).
- Spec 09's sign placed line (sign_watch.rs): the event check and `draw_watch::script_args` now `readable_always` (once
  per NPC and load, after the slot is taken); draw_watch's readers take the check as a parameter and its own lines stay
  budgeted. The add's entity and region from another caller: `readable_now`, a refusal puts the line off without
  taking the slot (`add_ids`; test `a_placement_read_the_budget_refused_is_put_off`).
- `readable_always`'s doc lists the new callers and the `readable_now` users. The switch text is unchanged (it already
  says the once-a-load checks are not limited). No other caller keeps a plain `readable` answer: `Known::check` asks are
  exempt, and objact_watch's array check was fixed by this spec's review.
- Nothing rejected. Gates: see PORT item 119's cross review bullet.
