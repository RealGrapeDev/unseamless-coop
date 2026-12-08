# 10 - The world mirror stops costing frames, and its per-world test is proven or it stands down

Date: 2026-12-08 (plan). Game: ELDEN RING 2.7.2.0. Paths relative to the repo root. Nothing built or run. Evidence
labels as in 01. Logs and clock as in 01.

Source: sweep B (B1 high, B4 medium), sweep A (spec 08 "did nothing on the guest", spec 11 "slowest single OS
queries"). No owner report names it; it is the largest cause of the host's dropped frames in this session.

## Goal

- No dropped frames from `world_mirror`: it never asks the OS about memory per read.
- Its "is this group per-world" test is right on 2.7.2.0 (so Gostoc and other NPC spot flags reach the guest, the goal
  of 2026-12-07c/08), or, if the layout cannot be proven, it stands down completely and costs nothing.

## What is true today

Hitches (live)
- Host totals at 08:29:49: 2560 OS memory checks (VirtualQuery) took 19.9 s; one site, `world_mirror.rs:215` (its
  `readable`), made 1285 of them and took 18.3 s, about 14 ms each. 123 of the host's 213 "slowest OS query" lines name
  it, 17-27 ms per single check, always on the same about 1.5 GB private committed region (the flag manager's heap).
- Host frames of 25 ms or more outside cutscenes: 1298; in 1126 our own time was over 4 ms, 1036 of them slow frames.
- Guest G2: world_mirror 148 checks (2.3 s), draw_watch.rs:489 1428 (1.0 s); in 147 of 312 windows our own time was
  20 ms or more.
- Why the budget does not catch it (static, our code): `os_query_budget` always lets one check through per frame and one
  check costs 10-35 ms; the host re-reads the groups every 0.5 s; `readable`'s answer cache key includes
  `draw_watch::generation()` (`check_key`), so it keeps being cleared; door_watch's region cache keeps answers 1 s.
- Log nit: the slow-frame line's "ours" counts OS queries twice (inside "module ticks" and again as "OS queries").

Did nothing (live, G2; static)
- G2 never logs "first answer after the join"; all 100 attempts were "group N node missing or not per-world - skipped
  (flag mode 1)" until the line cap at 08:08:10, including quest groups 3 (10 times) and 4 (8 times). Not the OS budget
  (that returns Busy instead). Yet `quest_watch` at 08:05:24 lists groups 3 and 4 as world buffers, so the per-world test
  is wrong on 2.7.2.0. Prime suspect: `in_world_tree`'s walk of flagman +0x158 (root at head+8, buffer at node+0x28),
  the only code reading that tree, its layout unverified.

## Decisions

1. **No per-read OS query.** The flag manager, its group map (+0x38) and the per-world tree (+0x158) are game-owned
   structures that live for the load; `world_mirror` checks each node's address against the flag manager's own heap
   range, learned once per load with ONE OS query (the region holding the flag manager's map head), and reads inside it
   without asking again. An address outside that range is not read (logged).
2. **The cache key drops `draw_watch::generation()`** (it has nothing to do with the flag heap); the key is (mode
   switches, load).
3. **The host re-reads groups only on change or load, at most every 5 s** (today 0.5 s).
4. **The skip line names its reason:** node missing / not per-world by the tree / tree unreadable / address outside the
   heap.
5. **Prove the per-world layout or stand down** (owner decision 11, default): if research cannot prove the tree layout
   (or find the game's own per-world test), the mirror's apply stands down for the build: `world_mirror` (173) keeps its
   index and its probes, its apply path returns "layout unproven" before any read, and the presence diff still logs.

## Research before code (read-only, results go in PORT item 152)

1. The per-world tree at flagman +0x158: its node layout (root, children, the buffer field), checked against the game's
   own code that walks it (the flag getter's per-world branch), and against `quest_watch`'s buffer list that worked live.
   - Found: fix `in_world_tree` / `world_buffers` to the proven layout.
   - Not found but the game has its own "is this group per-world" function: call it on the game thread instead.
   - Neither: decision 5 (stand down).
2. The flag manager's heap: whether the group nodes and tree nodes are allocated from one heap region that lives for the
   load (the region the slow queries named), so one query per load covers them. If not one region: keep a set of up to 4
   regions learned once per load, each by one query; more than 4 -> fall back to `door_watch::readable_cached` only (no
   new OS query in this module at all; unread nodes are skipped and logged).
3. Whether any of `world_mirror`'s reads happens off the game thread (they must not, with no per-read check).
   - If one does: that read keeps build 24's per-read check (budgeted), or moves to the game-thread tick; logged.

## Changes

### `crates/unseamless-coop/src/world_mirror.rs`

- `readable` -> `in_heap(addr, len)`: inside the learned range(s) (decision 1), else false; no `readable_now` call. The
  range is learned on the first tick after a load, once, through `door_watch::readable_now` (budgeted; Busy -> next
  frame).
- `check_key` without the generation; `BLOCKS_EVERY`-style host re-read at most every 5 s and on change (decision 3).
- `in_world_tree` / `world_buffers` per research 1; the skip line split (decision 4); the stand-down path (decision 5).

### `crates/unseamless-core/src/world_mirror.rs`

- The pure parts the tests below name: the learned-range test, the cache key without the draw generation, the host's
  5 s re-read rule and the skip reasons.

### `crates/unseamless-coop/src/net_watch.rs` (or wherever the slow-frame line is built)

- The slow-frame line's "ours" counts OS queries once (module ticks already include them); the OS figure is shown as
  "of which OS".

### `crates/unseamless-coop/src/draw_watch.rs`

- The `draw_watch.rs:489` check (1428 on the guest) uses the same once-per-load heap range if it reads the same structure;
  otherwise it is only re-checked when its pointer changes (research 2 says which).

### `crates/unseamless-coop/src/solo_rules.rs`

- Append `MirrorCheapReads` (205); `LIVE_ON` `true`; stamp `"[defaults 2026-12-08i]"`.

### `docs/PORT-2.7.2.0.md`

- Item 152; item 133 corrected (the per-world test that never passed on 2.7.2.0).

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `mirror_cheap_reads` | 205 | on | behaviour | build 24's per-read OS checks (and their hitches) |

Stamp `[defaults 2026-12-08i]`. `world_mirror` (173) is unchanged as a switch; decision 5 acts inside it.

## Log lines

- Once per load: `world_mirror: flag heap {base:#x}+{size:#x} learned ({ms} ms, 1 query)` or `... not learned
  ({why}) - no reads this load`.
- `world_mirror: group {g} skipped - {node missing|not per-world by the tree|tree unreadable|outside the heap}` (capped
  per load), and `world_mirror: first answer after the join: {n} groups per-world`.
- `world_mirror: per-world layout unproven - the mirror stands down (probes only)` once a session, when decision 5 holds.
- The 60 s OS-query summary line gains the per-site count (already there) so the next session shows world_mirror at
  about one query per load.

## Failure paths (what the player sees)

- Nothing visible: the mirror either works (NPCs appear on the guest) or stands down (as build 24, without its cost).

## Tests

`unseamless_core::world_mirror::tests`: `an_address_outside_the_learned_heap_is_not_read`,
`the_cache_key_ignores_the_draw_generation`, `the_host_rereads_at_most_every_5_s`, `skip_reasons_are_distinct`.
`solo_rules::live_default_tests`: 205 on, stamp `[defaults 2026-12-08i]`, end pinned at 205.

## Proof from normal play (no test sheet)

The whole session: the OS-query summary with world_mirror at about one query per load and no "slowest OS query" line
naming it; fewer slow frames. In a legacy dungeon: "first answer after the join" with a group count, or the stand-down
line.

## Still unknown

- Whether the mirror's groups really bring NPCs to the guest once the test is right (2026-12-07c/08's own unknowns).
- Whether draw_watch's checks read the same heap (research 2).

## Implementation notes

Built 2026-12-08 in the parallel copy `world_mirror_hitches` (NOT run in game; PORT item 152).

- Research 1 proved the layout (the game's own lookups of the `+0x158` tree in the mode-1 setup and the step after it:
  head, root, nil byte, key `+0x20`, the buffer at `+0x28` handed to the type-2 node's `+0x30`). Decision 5's
  stand-down was NOT needed and is not built. The real fault: the tree is keyed by the game's slot key, not the group,
  and holds at least the 10,000 keys of the groups 90000-99999, so build 24's walk stopped at its 8192-node cap, was
  never kept, and every group read "not per-world" (G2's skip lines came about 1.4 ms apart, one full walk each). Fix:
  `WORLD_TREE_MAX` = 131,072 (core), a whole walk kept for the (mode switches, load), its line with the node count. Review: the walk fix is behind
  `mirror_cheap_reads` (off = build 24's 8192-cap walk, which never wrote); the new lines belong to `world_mirror` (173).
- Research 2: answered from build 24's own logs: every world_mirror "slowest OS query" line on one PC named one region
  end (host 123/123, G2 41/41, G1 5/5), so one query from the lowest anchor covers the run; up to 4 learning queries a
  load (`HEAP_RANGES_MAX`), a lower address of the same run widens the range. The VirtualQuery answer starts at the asked
  page, so the first query asks at the lowest of the address and the two heads. draw_watch.rs:489 reads EMEVD event
  data, not the flag heap.
- Research 3: every read is on the game thread; nothing kept a per-read check.
- Deviations: (a) the range is learned through `door_watch::readable_now` plus a new `door_watch::cached_span` (the fresh
  region the answer kept; no second OS query), since `readable_now` returns only a bool. (b) `flag_man` no longer checks
  the manager object with cheap reads (it is read unchecked every frame by `mode_cheap`, as grace_map does), so the
  first query anchors in the heap, not on the manager. (c) Decision 3 reads "every 5 s, sooner (not within 0.5 s) after
  a load in the host's world"; a new ask is answered at once through the owed answer as before. (d) The skip reasons are
  six, not four: "flag mode not 1" and "own save or overlay node" are kept apart from "not per-world by the tree". (e)
  draw_watch's lines use the keep path's page answers (10 s a page per load and generation) instead of "only when the
  pointer changes". (f) The slow-frame "ours" with the switch on is ticks + hooks (OS queries already inside them),
  and its text says "of which OS queries {ms} ms". (g) The skip line is capped 20 a load (build 24: 100 a session).
- Switch: `mirror_cheap_reads` appended after `crit_every_enemy` (index 185 in the copy), stamp `[defaults 2026-12-08a]`
  in the copy; the merge assigns 205 and stamp `i`. Its test `mirror_cheap_reads_sits_after_boss_banner_far` pins adjacency, the
  table's end and the stamp; `crit_every_enemy_sits_after_parry_claim_watch` no longer pins the end.

### Review (2026-12-08, after the build; static and unit tests, NOT run in game)

Fixed:
- A partial tree was kept as the whole one (a node outside the heap skipped its subtree, then "not per-world by the
  tree"). The walk is now the pure `wm::walk_tree`; with the switch the first node not read ends it with its reason
  (`TreeFail`), and `skip_reason` gives "outside the heap" / "tree unreadable". Test `a_partial_tree_is_never_kept_whole`.
- A failed walk was walked again on every apply (a busy one every frame, a too-big one 8 per frame). Failures are kept
  for the key: over the budget 0.5 s, outside / unreadable 2 s, too many nodes the whole load; this walk's own budget
  refusal is told from a stale one.
- Learned ranges were trusted through loads (the key changes only at a load's end; a dead guest's reload keeps flag mode
  1). Now nothing is read while the player is not active (`world_load::active`, new); the ranges are dropped and learned
  again after it. PORT 152 says plainly this is a narrow load-long region cache, the kind item 136 declined for
  door_watch.
- Past the 4 learning queries: `door_watch::readable_cached` (no OS query) before "outside the heap" (research 2's
  fallback).
- The host's groups left out because of the heap are logged (`... not read on the host - outside the heap`, 20 a load).
- `mirror_cheap_reads` off now gives back build 24 entirely: the tree walk with the 8192 cap (no per-world writes); the
  switch's text says it is the switch for the first live per-world writes.
- Switch off: a buffer the OS calls unreadable reads "buffer unreadable", not "outside the heap" (new `GroupSkip`).
- Research 1's cross-check recorded in PORT 152 (quest_watch's type-2 nodes for groups 3 and 4; the 1.5 ms skip spacing
  fits only a walk past 8192 nodes); the tree lines now log `[flagman+0x190]`.

Rejected / kept as built:
- draw_watch's "only when its pointer changes": kept as the keep path's page answers (10 s a page per load and
  generation). A page is never trusted longer than 10 s, and an event slot's pointer can stay the same while its script
  is replaced (a load, a world reset), so a pointer-only rule would trust freed pages; 1428 checks become at most one per
  page per 10 s. Deliberate safety choice, not a gap.

Left open (need a live run):
- The tree's real node count and `[flagman+0x190]`; whether groups 3 and 4 are then found (if a whole tree still says
  "not per-world", decision 5's stand-down is next); whether the game releases part of the learned run while the player
  stays active (no proof either way; the ranges never outlive a load).

## Build 25 merge

- Build 25 merge (2026-12-08): final switch 205 `mirror_cheap_reads` (one above the plan's first table), stamp
  `[defaults 2026-12-08i]`, PORT item 152. `world_load.rs` holds both this spec's `active()` and spec 14's
  `log_scope()`. No combination failure.
