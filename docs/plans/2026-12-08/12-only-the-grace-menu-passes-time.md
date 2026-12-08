# 12 - Only the guest's grace menu passes the host's time; script and load time-sets stay local

Date: 2026-12-08 (plan). Game: ELDEN RING 2.7.2.0. Paths relative to the repo root. Nothing built or run. Evidence
labels as in 01. Logs and clock as in 01.

Source: sweep B (B5, medium).

## Goal

- The host's clock moves only when the guest chose "pass time" at a grace, as the owner's rule "a guest can do by hand
  everything the host can" means. Scripts and loads on the guest's game never move the host's sky and NPC schedules, and
  a late echo never moves the host's clock back.
- The time of day keeps cycling normally on both games (owner, 2026-12-08); only the guest's script and load time jumps
  stop reaching the host.

## What is true today

- Live: 11 requests went from the guest to the host and all 11 were applied: 10:30:00 three times (at the join and at
  loads, in the same millisecond as event 18000020's dump), then times that echo the host's own clock (host 08:16:05 =
  00:17, request 00:17:10).
- Static (our code): `solo_feel::pass_time_request` hooks the game's time set `0x140644750(WorldAreaTime, hour, minute,
  second)` and forwards every guest call (`guest_pass_time`, switch 60) whatever its caller; `host_pass_time` applies it.

## Decisions

1. **Forward only the grace menu's pass time:** the hook forwards only when its caller is the grace menu's pass-time path
   (research 1). Every other caller is left to the game (which drops a guest's own set, as vanilla) and logged.
2. **The host ignores a request that equals its own clock within 60 s** (an echo), logged.

## Research before code (read-only, results go in PORT item 154)

1. The callers of `0x140644750`: the grace menu's pass-time path (its return address), the EMEVD time-set instruction,
   the load path.
   - The menu path found: decision 1 keys on its return address (one return site, or a small set, recorded in
     check-source).
   - Not separable by return address: forward only while this player rests at a grace with the menu open (grace_watch's
     rest state, the talk menu active) and the time is one the menu offers; else not forwarded.
2. Whether the menu's call passes through a thunk that hides the caller (then the thunk's own caller is keyed).

## Changes

### `crates/unseamless-coop/src/solo_feel.rs`

- `pass_time_request`: decision 1's caller test before forwarding; `host_pass_time`: decision 2's echo test.

### `crates/unseamless-core/src/pass_time.rs` (new, pure)

```rust
pub fn forward(guest: bool, caller: Caller, resting_with_menu: bool) -> bool     // Caller: Menu | Script | Load | Other
pub fn is_echo(requested: (u32, u32, u32), host_now: (u32, u32, u32)) -> bool   // within 60 s
```

### `crates/unseamless-coop/src/solo_rules.rs`, `scripts/port/check-source.cjs`

- Append `PassTimeMenuOnly` (207); `LIVE_ON` `true`; stamp `"[defaults 2026-12-08k]"`. The menu return site(s) as
  landmarks.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `pass_time_menu_only` | 207 | on | behaviour | every guest time set is forwarded (build 24) |

Stamp `[defaults 2026-12-08k]`.

## Log lines

- `pass time: the guest's {menu|script|load|other} set {hh:mm:ss} (caller rva {x}) - {forwarded|left to the game}`.
- Host: `pass time: request {hh:mm:ss} from {peer} - {applied|ignored (echo of {hh:mm:ss})}`.

## Failure paths (what the player sees)

- A menu call not recognised: the guest's pass time does nothing (logged with its caller rva, so the next build fixes it).

## Tests

`unseamless_core::pass_time::tests`: `only_the_menu_is_forwarded`, `an_echo_within_60_s_is_ignored`.
`solo_rules::live_default_tests`: 207 on, stamp `[defaults 2026-12-08k]`, end pinned at 207.

## Proof from normal play (no test sheet)

Every join and load: "left to the game" lines for script and load sets and no host "applied" line. A guest pass time at
a grace: "menu ... forwarded" and the host's "applied".

## Still unknown

- Whether vanilla lets a guest pass time at all (it drops the set; the owner's rule is what keeps the feature).

## Implementation notes

Built 2026-12-08 in its own copy (NOT run in game; PORT item 154 holds the research answers):

- Research 1 and 2: the set's callers go through the thunk `0x1406443A0`, and the thunk's own caller, the time
  controller's ApplyTime step `0x14060F970`, runs both the grace's pass time and the event script's faded set (the
  event's immediate set `0x140576AC0` and FieldArea's world-ready check `0x140622A10` are told apart directly). So the
  set's return address is not enough, but the step one earlier is: the grace menu's talk command c1_135 calls the
  controller's request `0x1406103F0` from the talk executor (one return site, `0x140EAB806`), and the script's faded
  set uses another request. Instead of the fallback (rest state plus menu open), decision 1 keys on return addresses
  at both steps: an observe-only entry hook on the request remembers a talk-command request; the set is "menu" when its
  thunk's caller is ApplyTime and that request asked for the same time within 60 s. This is a return-address key, as
  decision 1 wanted, and needs no menu-state read.
- `forward`'s third argument is the switch (`menu_only`), not `resting_with_menu`: the menu evidence goes into the
  caller (`caller_of(sites, ret, thunk_caller, menu_request)`, with `menu_request_matches`). `Caller::Other` also covers
  the load code's one direct call of the set (`0x140AFD520`, inside an obfuscated stretch), logged with its rva.
- The host's echo test is under the same switch (off = build 24: every request applied). Several requests in one frame:
  echoes dropped, the last other one applied, the earlier ones logged as replaced. The host's log names the guest by
  its peer tag (the request queue now carries it; no wire change).
- Switch index and stamp in this copy: 185 and `[defaults 2026-12-08a]` (the task's rule for parallel copies); the
  merge gives it 207 and the plan's `[defaults 2026-12-08k]`. The newest-switch test is
  `pass_time_menu_only_sits_after_coop_write_saves`.
- Step 0's hook wrappers (`hook::place_jmp_back`) are not in this copy's base; the new hook uses solo_feel's own
  byte-checked `hook_entry` like the set-time hook beside it, for spec 07's mechanical switch to convert.
- check-source: the prologue and five charted call sites (CALL_SITES rows), all matching on 2.7.2.0.
- Review fix: the request hook is installed only when the switch file does not say `pass_time_menu_only` off at install
  (`solo_rules::pass_time_menu_only_off_at_start`, the `door_watch_off_at_start` pattern), so off at start is build 24's
  code image too. `hook_entry` now returns whether it hooked; without the request hook (off at start or a byte mismatch)
  the menu-only rule stays out of effect for the run (`pass_time::menu_only_in_effect`): every guest set is forwarded
  (build 24), so turning the switch on mid-run cannot leave the grace menu's pass time unforwarded. Test
  `pass_time::tests::without_the_request_hook_every_set_is_forwarded`.

## Build 25 merge

- Build 25 merge (2026-12-08): final switch 207 `pass_time_menu_only` (one above the plan's first table), stamp
  `[defaults 2026-12-08k]`, PORT item 154. No combination failure.
