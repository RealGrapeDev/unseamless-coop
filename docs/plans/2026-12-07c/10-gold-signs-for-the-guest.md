# 10 - Gold summon signs: the guest sees and uses every gold sign the host sees

Date: 2026-12-07 (plan; the session ran 2026-12-08 01:40-02:26 UTC). Game: ELDEN RING 2.7.2.0. All paths are relative
to the repo root. Nothing in this spec was built or run. Evidence labels as in 01.

Logs: H, G1, G2 as in 01. Each PC's own clock.

Source: the summon_signs judge (report 3, high confidence). It corrects build 22's spec 2026-12-06/09 and PORT item
115.

Owner: "The guest still cannot see the gold summon signs."

## Goal

- Every gold (NPC) summon sign the host's game shows is shown on the guest standing in the host's world, and only those.
- A guest who touches one summons that NPC into the host's world through the host's game, counted against the host's
  party limit (owner decision 5); the guest is told the result.
- Field signs (Stormhill and the like) placed by the host's scripts are mirrored onto the guest (owner decision 6).
- The host's own sign handling never changes.

## What is true today

Placement (live)
- Both games logged the same "placed an NPC sign" line for type 20, NPC 10000716 (Rogier), at L5 (G1) and again at L9
  (G2): the guest's line reads world type 1, lobby Client, signs 0 -> 1, about 70 ms and 20 ms after the host's on the
  shared clock (most likely the game's event sync of the host's 90005780; inferred). So PORT item 115's "90005780 waits
  forever on the guest" is wrong for the boss sign.
- The host saw, touched and summoned the NPC (touch summon, caller rva 0x5b20c1, party 2/6). No guest run has a
  summon-from-a-sign line.

Visibility (static)
- Every frame, the sign manager's update `0x140700490` sets the sign's shown byte +0x30 only when three tests pass: the
  busy test `0x1401D3000`, the rule `0x1406F3610` -> `0x1406F38C0`, and `0x1406FCD00`. The touch search `0x1406FB260`
  uses the same context and tests, so a hidden sign cannot be touched either.
- The context builder `0x1406F3D70` sets ctx+0x1C to "lobby word == 3"; for an NPC sign it sets ctx+0x1D from the shared
  visitor test `0x1409FA6D0` (its call returns at `0x1406F3EAB`), true on lobby 6 or when PMI+0x178 is set. A Client
  (ctx+0x1D set, +0x1C clear) has the co-op slots ctx+0x4 and ctx+0x8 forced to 2 (closed); ctx+0x0 is always 2.
- Types 0, 15 and 20 go to the case at `0x1406F3A4B`, which needs at least one open slot: the guest has none, so the
  sign is refused every frame, not drawn and not touchable. This is vanilla's phantom rule; none of our rules causes it.
- Both callers store "this is an NPC sign" into ctx+0x33 right after building the context; in that case ctx+0x33 = 1
  alone satisfies the last term, so the Furlcalling remedy is not a factor for gold signs (it gates player signs; the
  type-20 row's category byte is 0x15 and `0x1401DB170` returns 1 for it).
- `0x1406F3CE1`: ctx+0x69 (a debug byte copied from `0x143D70ED5`, 0 in the image) forces "shown" on every path.

## Decisions

From the judge, kept
1. **The host decides, the guest shows exactly what the host shows**: a host task reads each NPC sign's +0x30 (what the
   game's update just wrote) and sends the verdicts; the guest forces ctx+0x69 = 1 only for a sign whose entity the
   host shows (fresh within 2 s). Chosen over masking `0x1409FA6D0` (the documented alternative): it does not depend on
   the guest-local terms not yet read, does not hook a hot shared function, and is the owner's parity rule.
2. **A guest touch becomes a request to the host**: the guest's touch does not run its own summon; the host calls the
   game's summon `0x1406F8DB0` on its own sign, whose party-limit and asked-list checks decide (and settle two touches at
   once); the NPC reaches the guest through the game's party sync.
3. **Field signs**: the host's add hook sends the eight add arguments; a new hook on the delete `0x14060BF20` sends the
   sign's end; the guest adds its own copy through `0x14060BA50` with the event sign controller only when the block is
   loaded, the NPC is found and there is no sign for that entity yet (`0x1406FB650` refuses a duplicate), and deletes
   only copies it added. Visibility still comes from decision 1.
4. The Furlcalling remedy on a guest (white signs) is a separate item (owner decision: not tied to this fix).

## Research before code (read-only, results go in PORT item 135)

1. The touch handler `0x1405B1BB0` around its call of `0x1406F8DB0` (return `0x1405B20C1`): what it does with the
   return value; whether anything before or after (animation, menu, cooldown, a message) assumes the summon ran; which
   return value means "nothing happened".
2. `0x1406F8DB0` called from a host task instead of the touch: thread and lock assumptions in it and in `0x1406FE9D0` /
   `0x1409FC690`; its add-time caller in `0x1406FEDB0` is the model.
3. Prologues and landmarks for `0x1406F3440`, `0x14060BF20`, `0x1406F3CE1` and `0x1406F3DFC`; no relative operand in
   the moved bytes.
4. The sign-map walk for the host task: [CSEventMan+0x60]+0x48, the map head at +0x10, the size at +0x18, the sign at
   node+0x28, and +0x30 / +0x234 (the fields the update and the delete read).
5. Where cheap, the guest-local terms for the log line: what `0x14050ADD0` / `0x14050AD50` and the [rsp+0xE0] gate test;
   what SosDb+0x10 is.
6. The event sign controller ([0x143D6F788]+0x60) and `0x14060BA50` callable outside the EMEVD handler, on the game
   thread, with a loaded block.
7. Whether the touch thunk `0x1406F3600` (an Arxan stub) ends in `0x1406F38C0` and so honours ctx+0x69 (else the touch
   search is forced the same way at its own return site).
8. Progress kinds 57 `KIND_SIGN_SHOWN`, 58 `KIND_SIGN_SUMMON`, 59 `KIND_SIGN_RESULT`, 60 `KIND_SIGN_PLACED`, 61
   `KIND_SIGN_GONE`, checked against every KIND_ constant.
Stop rule: if research 1 finds no safe "nothing happened" return, decision 2 is not built (the guest sees the signs and
the host's touch summons as today) and the plan says so.

## Changes

### `crates/unseamless-core/src/npc_signs.rs` (new, pure)

```rust
pub fn force_shown(guest: bool, switch: bool, ret_site_ok: bool, npc: bool, lobby: u32, ceremony: bool,
                   host_shown: Option<(bool, Duration)>) -> bool     // fresh = within 2 s
pub enum Summon { Summoned, PartyFull, AlreadyAsked, NoSign, Busy }
pub fn encode_shown(list: &[(u32, u32, bool)]) -> String; pub fn decode_shown(s: &str) -> Option<Vec<(u32, u32, bool)>>
pub fn forward_touch(guest: bool, in_session: bool, switch: bool, npc: bool, ret_rva: usize) -> bool
pub fn may_add_copy(block_loaded: bool, npc_found: bool, exists: bool) -> bool
```

### `crates/unseamless-coop/src/sign_watch.rs`

- Host task (game thread, every 0.25 s, read only): walk the sign map (research 4); for each NPC sign (+0x234 != 0)
  send `SIGN_SHOWN {entity, block, shown}` on each change, and the whole list when a guest joins and after every load.
  No manager or loading -> nothing sent (the guest treats its entries as "no" after 2 s).
- Guest: a byte-checked Retn hook on `0x1406F3440`; the original always runs. It acts only when the return is
  `0x14070051E` (the update) or `0x1406FB36F` (the touch search), r8 == 1 (an NPC sign), lobby word 6 and PMI+0x178 ==
  0, the switch is on, [rbx+0x28] is non-null and its +0x234 is in the host's fresh "shown" set: then ctx+0x69 = 1 after
  the original returns. The busy and region tests stay the guest's own. Any other caller or doubt -> only the original.
- The existing hook at `0x1406F8DB9` (the summon), on a guest in a session, for return `0x1405B20C1` and an NPC sign:
  the original is not run; it returns research 1's "nothing happened" value, sends `SIGN_SUMMON {entity, block}` and
  shows "Summoning..." through `coop_messages::show`. A reply `SIGN_RESULT` shows the reason; no reply in 3 s -> "the
  host did not answer", nothing changes.
- Host: on `SIGN_SUMMON`, on the game thread, alive, not loading, no cutscene, its own sign with that entity in its map
  -> `0x1406F8DB0(its manager, its sign)`; reply `SIGN_RESULT`.
- Field signs: the add hook (host) sends `SIGN_PLACED` with the eight add arguments; a new byte-checked hook on
  `0x14060BF20` sends `SIGN_GONE {entity}` (a world reset also sends it). The guest adds / deletes its own copies
  (decision 3).
- The probe lines below, through `door_watch::take_line` with caps.

### `crates/unseamless-coop/src/flag_sync.rs`

- The progress dispatch gains the arms for kinds 57-61 (append-only table), forwarding to sign_watch.

### `crates/unseamless-coop/src/solo_rules.rs`

- Append `GuestNpcSigns` (177); `LIVE_NAMES`: `("guest_npc_signs", "the guest sees exactly the gold summon signs the host's game shows, a guest touch summons that NPC through the host's game, and field signs are mirrored (sign_watch.rs)")`;
  `LIVE_ON` `true`; `LIVE_FILE_STAMP` -> `"[defaults 2026-12-07q]"`.

### `scripts/port/check-source.cjs`

- The `0x1406F3440` prologue, the +0x69 test at `0x1406F3CE1`, the copy of `0x143D70ED5` inside `0x1406F3D70`,
  `0x1406F3610`'s tail jump to `0x1406F38C0`, the two call sites with their +0x33 stores, the `0x14060BF20` prologue.

### `docs/PORT-2.7.2.0.md`

- Item 135: the sign rule, the force byte, the touch request; item 115 corrected (the guest places the boss sign by
  sync); plan 2026-12-04/04's remedy note corrected (the remedy gates player signs; NPC signs pass on ctx+0x33).

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `guest_npc_signs` | 177 | on | behaviour | the guest's game decides alone (vanilla's phantom rule: no gold signs); the sign_view lines are still written |

Stamp: `[defaults 2026-12-07q]`. Progress kinds 57-61.

## Log lines

- Guest, once per (NPC, load) and on change, from the update caller: `sign_view: NPC {e} - game says {shown|hidden}
  (busy {b}, rule {r}, region {g}; slots {c0},{c4},{c8}, host-term {1C}, client {1D}, area {28}, npc {33}, pending {31},
  debug {69}); host shows {y|n|?} ({age} ms); forced {y|n}`; the same from the touch-search caller with its result.
- Host, on change: `sign_view: host shows NPC {e} {y|n} (party {p}/{limit})`.
- `sign_summon: guest touch NPC {e} -> request sent` / `sign_summon: request NPC {e} from {peer} -> {summoned|party
  full|already asked|no sign|busy} (party {p}/{limit})` / `sign_summon: result {r} after {ms} ms`
- `sign_mirror: added|refused({why})|deleted NPC {e} block {b}` / `sign_watch: guest copy of NPC {e} gone ({script
  delete|party|reset}) at {t}`

## Failure paths (what the player sees)

- No host verdicts (an older host, or the host loading): no gold signs on the guest (build 23).
- A forced sign the guest touches while the host cannot summon (party full, busy, no sign): the guest sees the host's
  reason; nothing changes.
- The host never answers: "the host did not answer"; nothing changes.
- A field sign copy that goes stale: never shown (decision 1's verdict gate).

## Tests

`unseamless_core::npc_signs::tests`: `caller_and_return_filter`, `npc_only`, `force_only_when_the_host_entry_is_fresh_and_shown`,
`shown_list_round_trip`, `touch_never_forwarded_when_off_or_not_a_guest`, `duplicate_add_refused`.
`solo_rules::live_default_tests`: 177 on, stamp `[defaults 2026-12-07q]`, end pinned at 177.

## Proof from normal play (no test sheet)

The next boss or field with a gold sign (Rennala's sign, Stormhill, any NPC helper): the guest's `sign_view ... host
shows y ... forced y` line, the owner's report that the guest saw the sign, and, if the guest touches it,
`sign_summon: request ... -> summoned` on the host and the NPC in both games. The first sign_view line also names which
guest-local term differs (the slots and the client term).

## Still unknown

- Whether any other guest-local term also refuses the sign (the line names them; the fix does not depend on them).
- Whether the touch thunk honours ctx+0x69 (research 7; the touch-search line shows it).
- Whether the guest's synced copy of a sign is removed when the host summons the NPC (the `gone` line answers).
- How the placement reaches the guest (inferred: event sync; the receive path was not read).
- What Seamless does (no source).

## Implementation notes

Built 2026-12-07, NOT run in game. Research answers in PORT item 135 (research 1 found a safe "nothing happened":
the touch handler ignores the summon's return value; the stop rule did not apply, decision 2 is built). Where the spec
and the code disagreed, the code's facts won:

- **The delete hook is on `0x1406FD8A0`, not `0x14060BF20`.** The thunk is 14 bytes ending in a relative `jne` to the
  manager delete, so a 14-byte steal would move a relative operand. The manager delete (15 bytes moved, no relative
  operand) is reached only by that jump; the hook acts only when [rsp] is the 2003[82] handler's return. The guest
  still deletes its own copies by calling the thunk.
- **Keepalive.** "Send on each change" and "the guest treats its entries as no after 2 s" conflict for a sign that
  stays shown: the host also resends its shown entries every 1 s (`npc_signs::KEEPALIVE`).
- **Ask first.** The host sends nothing until a guest asked (kind 57, id 0, text `?`, once per load at most every 5 s):
  a build 23 guest never asks, so it never gets kinds it does not know. "The whole list when a guest joins" is the
  answer to that ask.
- **The host looks the NPC up before it summons.** `0x1406F8DB0`'s NPC path dereferences the character lookup's result
  with no null test; the host calls the same lookup first and answers "busy" when it finds nothing.
- **The block in `SIGN_SHOWN` / `SIGN_SUMMON`.** The sign holds no block; it is the placement's block when the host's
  script placed the sign in this session, else 0.
- **Switch index and stamp.** `guest_npc_signs` is index 158 in this copy (after `rejoin_retry`), stamp
  `[defaults 2026-12-07h]`, 159 entries; the test checks adjacency (not 177 / `q`); the merge assigns the final index
  and letter.
- **The context hook forwards three stack slots.** The context takes one stack argument, but the port script's byte
  scan counts a local the update and `0x1406FE130` store at their [rsp+0x30] as a seventh argument; forwarding two
  unread slots of the caller's frame is harmless and keeps the check exact (row 7/7).
- **The view line** adds the site (`update` / `touch search`), reads `npc` from r8 (the hook acts only for r8 = 1; the
  callers store ctx+0x33 after the call returns), and gets "game says" from the busy read, the rule wrapper
  `0x1406F3610` for both sites (the touch search's thunk reaches the same rule) and the region test, all before the
  force. `?` where a read or a call was not possible.
- **"A world reset also sends SIGN_GONE" is not built.** A copy made stale by a host reset is never shown (the host's
  verdict gate); the guest logs a copy that is gone, and a later load may add it again.
- **The gone line** (first cut) said `reset` or `removed by the game (party or script)`, for copies this game added
  only; see the review below.
- **The request line** says `from a guest`, not the peer: no Steam ID in a log.
- **Three players.** Every answer is broadcast and reaches both guests; the request's nonce is seeded per process
  (`sign_watch::next_nonce`), so each guest takes only its own answer; the host's summon decides once.

### Review of build 24 (fixes; built, NOT run in game)

Thirteen review findings were checked against the code and the exe. What was fixed, what was not, and why:

- **The gone line now answers "Still unknown" 3.** The guest watches every NPC sign in its own map that a host verdict
  names (its synced boss sign included) or that it added (`npc_signs::Watched`). When one leaves the map, the line
  `sign_watch: guest copy of NPC {e} gone ({reason}; {added by this game|not added by this game}) at L{load}` gives the
  reason. `gone_reason` picks it: a load in between = `reset`; a `SIGN_GONE` "script" heard within 30 s = `script
  delete`; a "summoned" answer heard within 30 s = `party`; otherwise the host's verdict (`the host hides it too`, `the
  host still shows it`, `unknown`). The host's own touch of a gold sign is now sent as `SIGN_RESULT` with nonce 0, so a
  summon nobody on the guest asked for is named too. A copy the guest deletes itself is forgotten and gets only its
  `deleted` line.
- **Direct reads.** The sign map chain ([CSEventMan]+0x60 -> +0x48 -> nodes -> signs), the ceremony word (PMI+0x178)
  and the lookup's +8 are read directly on the game thread (`sign_watch::direct`: not null, user space, aligned). This
  is the same way the game's own update walks this map every frame. The first cut used `readable_now`, whose shared OS
  check budget could refuse the host's walk. The host then sent no verdicts, or told a touching guest "no sign". It
  also asked the OS about once a second (10-35 ms each). A walk that cannot finish now answers `busy`, never `no
  sign`.
- **Walk gating.** The host walks only while a build 24 guest asked in the last 75 s. The guest walks only when a host
  verdict, a waiting placement, a copy or a watched sign exists. With the context hook not placed, the tick reads
  only the lobby.
- **The ceremony word** is read only on a guest with the switch on, after the hook gate.
- **Refusal lines** are written once per placement and reason (`Mirror::first_refusal`), not once a load.
- **The host summons only a sign its own game shows now** (`host_answer`'s new `shown`): a hidden sign is `busy`.
- **The prediction is kept, and recorded.** The NPC path of `0x1406F8DB0` has no refusal after its party test and
  asked-list test: past them it always runs `0x1406FE9D0`, the lookup, `0x1409FC690`, the event ctrl's `0x14060B9C0`
  and the SOS call. The host's reads are the summon's own reads, so "summoned" is what the call does. The party count
  is not raised within the call: the live probe line of the host's touch reads "party 2/6 ... party then 2". So no
  outcome can be read back right after the call. An asked list longer than 64 nodes answers `busy` with no call. The
  finding's "the summon may refuse in ways the prediction does not model" is rejected for NPC signs.
- **The touch search's view line** calls the rule the way its stub does: `0x1406F38C0(ctx, &type, ctx+0x21, null)`,
  with the landmark `SIGN_RULE_CORE_PROLOGUE`, checked by the port script. The update's wrapper picks ctx+0x24 for
  some types, so the update keeps using the wrapper. The touch search's own pick is logged as the `sign_summon: guest
  touch NPC {e} -> request sent` line (the touch only reaches the summon for the sign the search picked).
- **Copies go when the guest leaves.** On the first frame its lobby is not Client, the guest deletes every copy it
  added through the thunk, with one `deleted ... (the session ended)` line each. At that point its world is still the
  host's: the in-place leave needs two frames with no session before it switches the world. A copy that cannot be
  deleted then (a load running) is named in its own line.
- **No add-time summon on a guest.** Both add-time calls of the summon in `0x1406FEDB0` ignore its return (static).
  While the mirror's add runs (a thread-local flag), the summon hook skips those calls on a guest, returns 0 and writes
  one line. This keeps a sign type that summons at once from adding the host's NPC to the guest's own party.
- **The ask runs out.** The host sends only while a guest asked within 75 s (`Publisher::asked`). Guests ask once per
  load and every 30 s (`ask_due`).
- **Mixed builds.** Progress is broadcast, so a build 23 member in a three-player session hears the sign kinds while a
  build 24 guest is there. Its own code (build 23) logs one warn per message: at most one a second while the host's game
  shows a gold sign, plus one per change. Build 24's flag_sync now writes at most 3 lines per unknown kind. Not designed
  out: the transport has no per-peer send, and slowing the keepalive would break decision 1's 2 s freshness.
- **Switch docs.** The add and summon hooks follow either `sign_watch` or `guest_npc_signs` at start. This is now
  stated in both switches' docs and in `guest_npc_signs`' description. `sign_watch` off still means "no probe line",
  which is build 23's behaviour for that feature.
- **Part A, a world reset on the host.** A placement of the host's script that is no longer in the host's map is sent
  as `SIGN_GONE` "map", with one line per walk. The guest then deletes its copy and forgets the placement. This also
  keeps `Mirror.pending` from holding signs the host no longer has. The host's script sends `SIGN_PLACED` again when it
  places the sign again.
- **Part A, how the placement reaches the guest.** The build 23 logs answer part of this. The guest's boss-sign placed
  lines name caller rva `0x56e385` (its own 2003[25] handler) and event 90005780 slot 65535 at world type 1. So the
  guest's own instance of 90005780 runs the instruction. What starts it there was not read.
- **Not done.** The second context call for player signs (r8 = 0) is out of scope (decision 4). The guest-local terms
  `0x14050ADD0` / `0x14050AD50`, the [rsp+0xE0] gate and SosDb+0x10 are not read; the view line names the context's
  own terms.
- **Tests added:** `npc_signs::tests::{a_sign_the_host_hides_is_not_summoned, the_ask_runs_out_unless_the_guest_asks_again,
  a_watched_sign_that_goes_is_named, a_refusal_is_logged_once_per_reason}`, `sign_watch::tests::
  {the_touch_searchs_rule_is_called_as_its_stub_calls_it, direct_reads_refuse_null_kernel_and_misaligned_addresses}`.

**Merged into build 24 (2026-12-07):** `guest_npc_signs` 177, stamp `[defaults 2026-12-07q]`;
`guest_npc_signs_ends_the_table` pins adjacency to `revive_full` and 177. Kinds 57-61 unchanged; the combat batch's
kinds 48-50 arms sit before this spec's capped unknown-kind arm, which stays last. The table's end (184 entries) and the
final stamp `[defaults 2026-12-07u]` are pinned by the combat batch's `parry_claim_watch_sits_after_smooth_enemy`; gates
run on the merged tree (PORT item 135).
