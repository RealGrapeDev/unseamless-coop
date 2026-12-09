# 08 - A partner's grace is touched the game's own way on both games

Date: 2026-12-09 (plan). Labels as in 01; times are the host's (the guest's clock about 4.3 s ahead).

Source: reports "the host sees LOST GRACE DISCOVERED again at a grace the guest found; bring the 'discovered' text
back" and "the guest gets a 'Table of Lost Grace' prompt near The First Step and cannot sit at The First Step grace".
Merged: both go through the game's touch request (`0x1405963D0` -> `0x1401C9C60`) and the grace-usable answers.

## Goal

A grace one player discovers is touched on the other game the way the game touches it: no second LOST GRACE DISCOVERED
later, and the grace is usable (sit, rest, travel) on both. A near partner gets the banner and then a short text; a far
one the text.

## What is true today

- LIVE (host): after each guest find, the host later sent its own 4079 and the game banner played: Gatefront 76111
  (guest touch 00:53:08.2, our banner 08.7, host own 4079 26.5, TextEffect 27.1), Stormhill Shack 76102, Groveside Cave
  73103, Castleward Tunnel 71002.
- STATIC: the remote touch handler `0x14059D570` marks the grace touched (the touch request `[0x143D61EB0]` via
  `0x1405963D0` -> `0x1401C9C60`) only when gate `0x140593A90` passes (Client only, 2026-12-08/09). The host's own touch
  handler `0x14059D4E0` later replays the find.
- LIVE (guest): grace_gate for 1042361951 (The First Step) at L6-L8: env 37 "-" or 0, env 38 0; "interact pressed 1.4 /
  2.3 / 0.7 / 1.1 m ... no env 56 = 1" (01:14:06, 01:17:16, 01:20:11, 01:20:14); Stormhill 1041381950 the same at
  01:02:00/:13. PORT 155: the guest's list entry +0x12 at 0 for a grace lit by the partner (`grace_list_repair` 87 off).
- LIVE (guest): it left the Roundtable by the exit trip (rva 0x596686) with 11101950 still listed; solo_rules answers
  "grace usable" 1 for 11101950 with its asset unresolved. That this made the Table prompt is a guess (low).

## Decisions

1. Host: in flag_sync's 0x0e-in path (`note_touch` with Partner, game thread), when this game is lobby Host and a
   partner's 4079 names a BonfireWarpParam entity, call the `0x1405963D0` target with &entity once per grace per session
   (what the Client branch does).
2. Guest: a grace the host discovered is lit on the guest through the same touch request (the guest branch exists),
   not by the flag overlay alone, so the game writes the guest's own list entry, +0x12 included.
3. Text (owner): `banners::grace_banner`'s near result = the banner, then `coop_messages::show` "<who> discovered
   <place>" about 2 s later. Far stays text only.
4. A grace whose block is not loaded (11101950 / 0xb0a0000 outside m11_10) answers 0 in the grace-usable hook and the
   env 37 answer. Fallback: limit "asset unresolved -> usable" to graces in the player's current block.

## Research before code (PORT item 165)

1. r1: `0x140593A90`'s lobby test (Host fails). r2: `0x1401C9C60` only writes the request (no send, no banner). r3: the
   local touch trigger (caller of `0x14059D4E0`) tests the request or the state it latches, not only the flag.
   r3 fails -> fallback: game_banner's request hook resets a row-11 TextEffect request to -1 for a grace already
   announced from a partner touch, skips the place-name popup `0x14080EBB0` for it, and drops the host's echo 4079.
2. r4: `0x1401C9BC0` (env 37, +0x11) and `0x1401C9AC0` (env 38, +0x12): what writes +0x12 for a touch-lit grace vs a
   flag-lit one. Not writable the game's way -> answer env 37/38 from the flag on the guest for host-lit graces (PORT
   155's alternative).
3. r5: does the guest's Roundtable grace talk or rest region survive the 0x596686 exit trip?
Stop rule: none of r3 and its fallback holds -> 216 reserved, decisions 3-4 still ship.

## Changes

- `crates/unseamless-coop/src/flag_sync.rs` (`note_touch`): decisions 1-2.
- `crates/unseamless-core/src/banners.rs` and `crates/unseamless-coop/src/game_banner.rs`: decision 3; r3's fallback.
- `crates/unseamless-coop/src/solo_rules.rs` and `grace_watch.rs`: decision 4, the press probe; `PartnerTouchRequest`
  (216), `GraceUnloadedUnusable` (217), stamp `[defaults 2026-12-09g]`.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `partner_touch_request` | 216 | on | behaviour | build 25: the host's touch replays; the guest lit by the flag only |
| `grace_unloaded_unusable` | 217 | on | behaviour | an unresolved grace answers usable (build 25) |

## Log lines

- `grace_touch: partner touch {entity} -> {host|guest} touch request set (was {old})`.
- `grace_banner: near -> banner + text {flag}`; fallback only: `grace_banner: own repeat of {flag} suppressed
  (announced {dt} s ago)`.
- `grace_gate: press -> env 56 asked by script {s} ESD {esd} block {b} grace {entity} at {dist} m, ActionButtonParam row
  {r} text {t}` (every interact press); `grace_gate: entity {e} block {b} not loaded - usable 0`.
- `grace_list: guest entry {entity} +0x10 {a} +0x11 {b} +0x12 {c} after light by {touch|flag}`.

## Failure paths

- r4's fallback missing: the guest still cannot sit at a host-lit grace until it touches it itself (build 25), logged.

## Tests

`banners::tests`: `near_gives_banner_then_text`; `solo_rules` pure: `an_unloaded_grace_is_unusable`.

## Proof from normal play

Every grace found by one player: "touch request set" on the other; no later own 4079 or TextEffect when the other walks
up; the guest sits at host-lit graces (+0x12 = 1 in the list line).

## Still unknown

- What the "Table of Lost Grace" prompt really was (the press probe answers it).

## Implementation notes

- Built 2026-12-09 (build 26, NOT run in game). Switches 216 `partner_touch_request`, 217 `grace_unloaded_unusable`,
  stamp `[defaults 2026-12-09g]`, PORT item 165.
- r1, r2, r4 hold (static); r3 holds by inference (the check lights the latched entity, the Client's silent path).
  r5 not researched. The request lasts one frame and only a running grace check takes it, so the request waits for the
  grace's block to be loaded.
- Decisions 1-2 live in game_banner's frame tick (not flag_sync `note_touch`): every partner 4079 is requested once
  per session on host and guest through the byte-checked setter `0x1401C9C60`, read back 3 s later, retried up to 3
  tries. On a guest the grace-check repair also runs with 216 on, judged by +0x12.
- Decision 3: a near banner, then our text 2 s later (`banners::text_after`).
- Decision 4: `unloaded_grace_answer` (BonfireWarpParam block vs the loaded blocks): no lift and env 37 = 0 on a guest.
- The press probe (leave_watch) logs every interact press near a grace in a session with who asked env 56; the
  ActionButtonParam row is not read.
- Tests: banners `near_gives_banner_then_text`, `a_partner_touch_is_requested_once_its_block_is_loaded`; solo_rules
  `an_unloaded_grace_is_unusable`, `grace_unloaded_unusable_ends_the_table`.
- Open: r3 live, r5, the Table prompt (the press probe answers it).
