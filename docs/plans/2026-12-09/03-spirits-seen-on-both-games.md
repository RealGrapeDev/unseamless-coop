# 03 - Spirit summons are seen on both games outside the Colosseum

Date: 2026-12-09 (plan). Labels and clock as in 01 (guest = host + 4.4 s here).

Source: report "the guest cannot see the host's spirit summons".

## Goal

Each player's spirit ash summon appears on the other game, both ways, in any map.

## What is true today

- LIVE: H 01:00:52.977 three "create sent" (m31_03 boss fight); the host's tally 0x4e x3 198 B sent; the guest's tally
  0x4e x3 198 B read; no "spirit create read" line on the guest (budget 300, 3 used), ever, in any log. The delete 0x4F
  reached the guest's delete read (H 01:01:35.55).
- STATIC: dispatcher `0x14050E410` -> thunk `0x140C9D190` -> reader `0x140CA5800` (type 0x4E) -> per-element check
  `0x140CA89A0` (one caller, `0x140CA5972`), which accepts only blocks built from 0x2D000000/0x2D010000/0x2D020000 (m45,
  the Colosseum). Any other block drops the message before the create read `0x1404B7D80`. spirit_share's five arena
  patches never covered it. Spec 2026-12-08/06's bells worked.
- Confidence: high on the drop; medium-high that element+4 is the block id.

## Decisions

1. A Retn hook (`hook::place_retn`, entry bytes checked) on `0x140CA89A0` returns `elem+4 != -1` (the game's own -1
   refusal kept).
2. `spirit_share::create_read` / `guard_create`: a create whose block is not loaded here waits in a pending list and is
   re-sent through the RECORDS path after "finished a load" or when that block loads.
3. No wire change; works both ways.

## Research before code (PORT item 160, beside 148)

1. R1: how `0x1404B7D80` uses the block id (a safe lookup or not) and whether the position (+0x1C..) is block-relative.
   Safe refusal -> skip decision 2, log only. Unsafe -> decision 2 required.
2. R2: can the hook sit on the check's entry (tiny function, chained unwind)? Fallback: patch the call at `0x140CA5972`
   to our thunk with the same rule.
Stop rule: neither R2 path is placeable -> 210 reserved, probes ship.

## Changes

- `crates/unseamless-coop/src/spirit_share.rs`: the hook, the pending list, the re-send.
- `crates/unseamless-core/src/spirits.rs` (pure): `accept_create_block(block: i32) -> bool`, `pending_ready(...)`.
- `crates/unseamless-coop/src/solo_rules.rs`: `SpiritCreateAnyBlock` (210), stamp `[defaults 2026-12-09b]`.
- `scripts/port/check-source.cjs`: the check's prologue and its call site.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `spirit_create_any_block` | 210 | on | behaviour | build 25: the game's Colosseum-only check |

## Log lines

- `spirit_share: 0x4E element block {b:#x} accepted (Colosseum check skipped)` (first per load).
- `spirit_share: create for {h} held: block {b:#x} not loaded here (re-sent at load)`.
- Existing: `solo_feel: spirit create read ...`, `spirit_share: copy {h} 1 s after its create: ...`.

## Failure paths

- Hook not placed: build 25 behaviour, one install line.

## Tests

`spirits::tests`: `any_block_but_minus_one_is_accepted`, `a_create_for_an_unloaded_block_waits`.

## Proof from normal play

The next spirit summon by either player: "accepted", "create read" and the "1 s after its create" line on the other
game.

## Still unknown

- Whether a copy placed by a block-relative position needs the summoner's block loaded (R1).

## Implementation notes

Built 2026-12-09 (NOT run in game; PORT item 160). **Stopped by the stop rule's spirit: research broke the design.**

- Static: the element check `0x140CA89A0` refuses -1 and the three Colosseum blocks and accepts every other block (the
  plan read it the other way round). Decision 1 (`elem+4 != -1`) would only change the Colosseum; the host's m31_03
  creates already pass it. The fallback (the call-site patch) has the same rule, so it fails too.
- R1: the create read's spawn looks the block up null-safely (loaded: block origin + a block-relative position;
  unloaded: the open-world grid step, then another fallback place). Decision 2 is not needed.
- R2: the check's entry is hookable (21 bytes, no relative operand, inside its 0x1F-byte first chunk).
- Switch 210 `spirit_create_any_block` reserved (on, gates nothing, "reserved: not built in build 26 (see PORT item
  160)", stamp `[defaults 2026-12-09b]`, one install line in solo_rules).
- Probes (spirit_share.rs, budget 120): a log-only `Retn` hook on the check (answer unchanged) logging each element's
  handle, owner, block and the game's verdict; the block of each create sent. Port script: the prologue and the reader's
  call site (`SHARE_BLOCK_CHECK_RETURN_OFFSET` in `SHARE_READER_OFFSET`) match.
- Tests: `spirits::tests::the_game_refuses_only_minus_one_and_the_colosseum`, `the_check_probe_names_the_refusal`,
  `solo_rules::live_default_tests::spirit_create_any_block_sits_after_guest_rest_story` (the spec's two test names
  belonged to the unbuilt decisions).
- Open: what drops the guest's creates (the reader read 3 x 66 B in build 25 and the create read never ran; the probe
  lines locate it).
