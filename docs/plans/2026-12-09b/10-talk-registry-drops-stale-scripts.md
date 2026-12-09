# 10 - Talk: stale scripts leave the registry; same-owner scripts counted

Date: 2026-12-09 (plan). Labels and clock as in 01.

Source: the build 26 check of spec 2026-12-09/09 (not reported by the owner): 219 `talk_on_mirror` worked for Melina;
218 `talk_key_owner` was not exercised (no Roundtable visit) and has a latent gap.

## Goal

A relayed NPC line starts on exactly one script, and a key's END never waits on a script that no longer runs.

## What is true today

- LIVE (219): Melina's second talk (H 04:50:22-33, 10001300/10001100/10001105) played on the guest's mirror, "speaker
  present yes", the END received. Her first talk went during the hung scene start (spec 06).
- LIVE (218 not exercised): no Roundtable visit; the only relayed talk was ESD 3000 (no owner by design).
- LIVE (research probe): (ESD, block) keys hold 2-6 scripts, and owner tags repeat: "key 2000/0x3c2a2500 has 5
  scripts: owners [e1042370100 x5]", "key 223006000/0x3c2b2500 has 2 scripts: owners [e1043370750 e1043370750]".
- STATIC (source): `talk_keys::Registry` clears only on a load change; `note` keeps every script seen (8 per key);
  `owner_tag` gives every script of one character the same tag; `key_playing` counts every script of the key.
- INFERRED (medium-low): the repeats are re-created scripts of one character. If two were alive at once, a line keyed
  e<entity> could start on both; a stale one could hold a key's END. No harm seen.

## Decisions

1. Under 218: a registry script not updated for 120 frames leaves its key (in `note`, before the order is taken); the
   order of the rest is kept. END counts only scripts still in the registry.
2. Probe (always, with talk_sync): on each update of a key with 2 or more scripts, how many of its scripts updated in
   the last 30 frames, by owner; one line per key and load at the first time two of one owner are live together.
3. If the probe shows two live scripts of one owner: the next build tags them e<entity>.<n> (order within the entity);
   not built now (the wire word would change for one unproven case).

## Research before code (PORT item 179)

None (source and logs only). Check that a talk line can only start on a script's update (talk_sync's update hook), so
a pruned, non-updating script never needed a tag.

## Changes

- `crates/unseamless-core/src/talk_keys.rs` (pure): `Script.seen_frame`, `STALE_FRAMES` 120, `Registry::prune`,
  `live_by_owner(key, frame, 30)`.
- `crates/unseamless-coop/src/talk_sync.rs`: pass the frame; the probe line.

## Live switches

None new (218 kept; off = build 25 keys with no owner, as before).

## Log lines

- `talk_sync: key {esd}/{block}: {n} scripts, live in 30 frames by owner [{owner} x{k} ...]{; two live of one owner}`
  (first per key and load, 40 a session).
- `talk_sync: key {esd}/{block}: script {s} dropped (no update for {f} frames)` (20 a session).

## Failure paths

- A script that pauses longer than 120 frames and returns: it is noted again as new (a new order); logged.

## Tests

`talk_keys::tests`: `a_stale_script_leaves_the_key`, `a_returning_script_is_noted_again`,
`live_by_owner_counts_only_recent_updates`, `end_ignores_pruned_scripts`.

## Proof from normal play

A Roundtable visit: the key lines show whether one owner has two live scripts; lines relayed and ended once.

## Still unknown

- Whether same-owner scripts are ever live together (the probe).

## Implementation notes

Built 2026-12-09 (NOT run in game), PORT item 179. No new switch: the prune and the END rule are part of 218
`talk_key_owner` (off: build 25 keys, nothing pruned); the probe runs whenever the registry is fed (218 or 219 on, as
the build 26 owner lines).

- Research (source only): a received line starts only in talk_sync's `apply` on the update of the script it plays on
  (the game's talk start on that script's own instance, on the thread updating it); `first()` (an owner-less line's
  script) is read during an update of the same (ESD, block), after that update's prune. So a pruned script, which by
  definition does not update, can start nothing and never needed a tag; with the prune it also stops being the
  "first script" an owner-less line waits on.
- core talk_keys.rs: `Script.seen_frame`, `STALE_FRAMES` 120, `LIVE_FRAMES` 30; the registry keeps each script's order
  as noted (a per-key counter), so pruning an earlier script leaves the others' order tags as they were, and a
  returning script gets the next order (failure path). `Registry::prune(load, frame)` (every key of the load; empty
  keys go), `scripts`, `live_by_owner(load, key, frame, 30)`, `others_live(load, key, tag, script, frame)` (tag 0, the
  ESD 3000 key, counts any script).
- talk_sync.rs: `owner_of` takes the frame; under 218 it prunes before `note` and logs each dropped script; a key with
  2+ scripts gets the probe line (first per key and load, then the first time two of one owner are live; 40 a
  session). The END hold ("another script of the key still plays") now also needs `Env::others_live`: with no other
  script of the key in the registry the END goes on the first idle update (build 26 waited up to 2 frames / 0.25 s);
  a busy registry answers yes (build 26).
- Lines: `talk_sync: key {esd}/{block}: {n} scripts, live in 30 frames by owner [{owner} x{k} ...]{; two live of one
  owner}`; `talk_sync: key {esd}/{block}: script {s} dropped (no update for {f} frames)` (20 a session).
- Decision 3 (the e<entity>.<n> tag) not built, as planned.
- Tests: `talk_keys::tests::a_stale_script_leaves_the_key`, `a_returning_script_is_noted_again`,
  `live_by_owner_counts_only_recent_updates`, `end_ignores_pruned_scripts`;
  `talk_sync::key_probe_tests::the_live_line_names_owners_and_two_of_one`,
  `the_live_line_comes_once_per_key_and_load_then_once_for_two`.
