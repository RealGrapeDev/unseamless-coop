# 12 - The host's spirit summons on the guest: probes name the drop, a fallback create (210 built)

Date: 2026-12-09 (plan). Labels and clock as in 01.

Source: open item since build 25 ("the guest cannot see the host's spirit summons"); build 26 shipped 210
`spirit_create_any_block` reserved with an element-check probe (PORT 160).

## Goal

A spirit summoned by any player appears on every other game; if the game's own 0x4E is refused, our copy of the same
record creates it through the game's own create read.

## What is true today

- LIVE b26: not exercised (no spirit summoned; the element probe never fired).
- LIVE b25 (re-read): the guest's tally shows 0x4E x3 (198 B = 3 x (1 + 65)); its 0x4F delete read ran 3 times at
  G 01:01:39.98, matching the host's delete send. No create read ever ran, in any build.
- STATIC: the create read 0x1404B7D80 has one caller, the per-frame step 0x14050E410 (from the WorldChrMan step
  0x140512180). The step passes the arena gate (patched), calls the 0x4E reader 0x140CA5800 through the thunk 0x140C9D190
  (the reader's only caller) in a loop, and for each 0x48-byte element of the reader's output calls the create read with
  rcx = [WorldChrMan + 0x1E538] (skipped when null). The 0x4F path in the same step, through the same pointer, worked.
- STATIC (this plan, read-only): the reader polls type 0x4E with 0x140CB1EE0 (every member, buffer 0x800; 0 bytes ->
  returns 0, normal), reads the count byte, then per element: clear 0x140CA7EC0, parse 0x140CA7F60, check 0x140CA89A0;
  a failed parse or check, or bytes left over, refuses the whole message (returns 0, nothing handed on); success hands
  the elements to the caller's output (0x140C9A550) and returns 1. No sender or session test in the reader itself. The
  parsed element is the 0x48 struct the create read takes (+4 block, +8 handle, +0x10 owner, +0x18, +0x1C..+0x24
  position, +0x28..+0x44).
- So the drop is one of: the parse, the check, leftover bytes, or [WorldChrMan + 0x1E538] null at that frame.

## Decisions

1. Probes (ship whatever else): log-only Retn hooks on the reader (verdict, poll size, count byte, bytes left, the
   member it came from) and on the parse (verdict, bytes consumed), beside b26's element-check probe; at each create
   read, the element. A log line when the step finds [WorldChrMan + 0x1E538] null with a 0x4E pending.
2. Fallback behind 210: the owner's create-send hook already keeps each 0x48 record (spirit_share RECORDS); send it to
   the members in our own message (the next free progress or side-channel kind, decided at build); the receiver, on the
   game thread inside the same step (after the reader loop), calls the create read itself with the record, through
   guard_create (the b25 slot rules). Only when the reader refused a 0x4E in the last 1 s, or no create read for that
   handle came within 1 s of our record; a later game create for the same handle is dropped by guard_create.
3. Teardown and delete stay the game's (0x4F worked).

## Research before code (PORT item 181)

1. The sender's 0x48 record vs the parsed element: compare the generator's fills with the parse's writes field by field
   (expected the same type: both 0x48, same handle/owner/block offsets).
2. The create read from our hook: the BuddyMan argument is [WorldChrMan + 0x1E538] read in the same step; the same
   thread as the game's own call; no lock taken around the game's loop (check the step's body between the reader and the
   create call).
3. Why a 65-byte element would fail the parse or the check for an m10/m31 block (the probes answer it live).
Stop rule: 1 or 2 fail -> 210 reserved again, the probes ship.

## Changes

- `crates/unseamless-coop/src/spirit_share.rs`: the reader and parse probes; the record send and the fallback create.
- `crates/unseamless-core/src/spirits.rs` (pure): `fallback_create_due(refused_at, record_at, created) -> bool`;
  the record's wire form.
- `crates/unseamless-coop/src/solo_rules.rs`: 210 reserved -> built (same index, name, default on).

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `spirit_create_any_block` | 210 (reserved -> built) | on | behaviour | build 26: the game's own 0x4E only |

No stamp (reserved -> built, same default). The switch name is kept.

## Log lines

- `spirit_share: 0x4E reader: {accepted|refused} poll {n} B, count {c}, left {l} B, from member {m}`.
- `spirit_share: 0x4E parse: {ok|refused} after {b} B`.
- `spirit_share: the create step's BuddyMan pointer is null with a 0x4E pending`.
- `spirit_share: fallback create for handle {h} (owner {o}, block {b}): {created|guard refused (why)}`.

## Failure paths

- The fallback creates a spirit the game also creates later: guard_create refuses the second (one handle, one spirit).
- The record holds a block not loaded here: the spawn's own fallback place (PORT 160 R1: no crash path).

## Tests

`spirits::tests`: `a_refused_create_falls_back_once`, `a_game_create_cancels_the_fallback`, `the_record_round_trips`;
`solo_rules::live_default_tests::spirit_create_any_block_is_built`.

## Proof from normal play

Any spirit summon by the host: on the guest either "reader accepted" and the create read, or "refused" with the step
named and "fallback create ... created".

## Still unknown

- Which step refuses (the probes).

## Implementation notes

Built 2026-12-09 (build 27), NOT run in game. PORT item 181. Switch 210 `spirit_create_any_block` reserved -> built
(same index, name, default on; no stamp).

- R1 (static): the create send `0x140CA1030` appends its record to the message's list with the element copy
  `0x140CA76F0`, the same copy the reader uses for each parsed element, and the reader hands the list's 0x48-byte
  elements to the step: the sender's record and the parsed element are one type. The parse fills +0 .. +0x43 (65
  bytes) from the stream; everything it reads is in the sender's record.
- R2 (static): the step `0x14050E410` keeps WorldChrMan in rsi and reads BuddyMan `[rsi+0x1E538]` before each create
  read (skipped when null); no lock around the reader loop or the create calls; the 0x4F deletes follow through the
  same pointer. The fallback runs in a returning hook on the step, after the original (same thread, same step).
- Probes (log only): the reader `0x140CA5800` (23-byte entry) and the parse `0x140CA7F60` (a leaf with no unwind
  entry; 15 bytes moved, its two short branches relocated by the hook library, target outside the moved bytes) are
  hooked; the poll's length and member come from net_trace's per-member read (type 0x4E, atomics); the element check
  hook counts refusals. One reader line per polled message, a parse line, the null-BuddyMan line once per load.
- Fallback: the owner's create send hook also reports the record as progress kind 78 (id = handle folded, who = 144
  hex characters; 75-77 are taken by specs 13, 16, 06). The receiver keeps it (unless its handle is already here or
  the game created it in the last 30 s, or its block is -1 / the Colosseum's) in `spirits::Fallbacks`; in the step
  hook a record is due at once after a reader refusal within 1 s, else 1 s after it came, never after 5 s; it is
  created once by calling the (hooked) create read, so `guard_create` and the build 25 slot rules apply.
- Deviations: a 0x4F delete that comes before a due record is not seen (the delete read is not hooked): a spirit
  dismissed within ~1 s of its summon could be created here from the record; no member check beyond "in a session".
- Mixed builds: a build 26 peer logs kind 78 as unknown (3 lines a session) and ignores it.
- Lines: `spirit_share: 0x4E reader: {accepted|refused (a parse|the element check|bytes left over|step unknown)} poll
  {n} B, count {c}, left {l} B, from member {tag}`; `spirit_share: 0x4E parse: ok x {n}` | `refused after {b} B
  (element {k})`; `spirit_share: the create step's BuddyMan pointer is null with a 0x4E pending`; `spirit_share: record
  kept for handle ...`; `spirit_share: fallback create for handle {h} (owner {o}, block {b}): {created|guard
  refused ...}` (150 a session).
- Tests: `spirits::tests::a_refused_create_falls_back_once`, `a_game_create_cancels_the_fallback`,
  `the_record_round_trips`; `solo_rules::live_default_tests::spirit_create_any_block_is_built`.
