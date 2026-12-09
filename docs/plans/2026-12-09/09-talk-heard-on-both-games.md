# 09 - NPC talk is heard on both games (the Roundtable, Melina's mirror)

Date: 2026-12-09 (plan). Labels and clock as in 01.

Source: reports "neither player hears the Roundtable dialogue the other starts" and "the host could not hear the
guest's Melina" (encounter 4). Merged: both change `talk_sync`'s key and start choice.

## Goal

A line one player's NPC talk plays is heard on the other game, once, on the right character.

## What is true today

- LIVE (guest, Roundtable): 100 "sent line talk 31400100" / "sent END" pairs in the same frame, 80 us apart, ESD
  314001110 block 0xb0a0000; the host received each line and its END in one frame (silence). Guest 01:12:25 played the
  host's 31400200 line 0 on script ...040340 while the talk-question script of the same key was ...bcf990; lines 1 and 4
  "absorbed (both games play it)". Both logs: "talk_watch lines: 200 in load L5" (cap gone in under 2 s).
- LIVE (host, Melina): the relayed ESD 3000 line 0 started at 01:08:09.28 on script 0x...a380 (no character), 18 s
  before the mirror existed; lines 1-8 only marked seen_playing.
- STATIC: talk_sync keys by (ESD, block); `start_or_skip` matches any script by key (3000, 0xffffffff).

## Decisions

1. Key = (ESD, block, owner entity): owner = the instance's +0x40 handle resolved through `0x140508CD0` (as
   `boss_talk_local`); entity 0 -> the script's order.
2. Talker: a key is playing if any of its scripts is active this frame; END only after no script of it was active for 2
   frames running.
3. Listener: start on the script whose owner matches; "both play it" only when that owner's instance played the line
   on its own, never from our start.
4. ESD 3000 (Melina): start a received line only on the mirror's own talk script (`HER_TI` / that sender's mirror
   controller); hold it while the sender's SHOW is pending or armed; when the mirror is created mid-talk, start the
   current line on it (reset the entry from seen_playing). After 5 s with no mirror, today's behaviour.
5. talk_watch counts identical repeats instead of logging each frame.

## Research before code (PORT item 166)

1. Log the +0x40 owners of scripts sharing a key, once per key per load. Same NPC -> decisions 2-3 alone with one
   active-script choice; different NPCs -> decision 1 separates them.
2. Does an ESD 3000 instance with no character play voice? The relay start line answers it; either way decision 4 holds.
Stop rule: owners unreadable -> decisions 2, 4, 5 ship, 218 reserved.

## Changes

- `crates/unseamless-coop/src/talk_sync.rs`: `step` / `on_update` / `start_or_skip`: decisions 1-4; talk_watch folding.
- `crates/unseamless-coop/src/melina_mirror.rs`: expose the sender's mirror script and SHOW state to talk_sync.
- `crates/unseamless-core/src/talk_keys.rs` (new, pure): `key_playing(scripts) -> bool`, `end_due(frames_idle)`.
- `crates/unseamless-coop/src/solo_rules.rs`: `TalkKeyOwner` (218), `TalkOnMirror` (219), stamp `[defaults 2026-12-09h]`.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `talk_key_owner` | 218 | on | behaviour | build 25 keys and END per script |
| `talk_on_mirror` | 219 | on | behaviour | a Melina line starts on any ESD 3000 script |

## Log lines

- `talk_sync: key {esd}/{block} has {n} scripts: owners [{entity}...]` (once per key per load).
- `talk_sync: END for {base} held - another script of the key still plays`.
- `talk_sync: {n} repeats of line {base}/{line} folded`.
- Relay start: `speaker present {yes|no}` (controller +0xA8); `talk_sync: line {l} of {talk} held for the mirror` /
  `started on the mirror (mid-talk)`.

## Failure paths

- Wrong owner match: the line plays on the first script (build 25), logged.

## Tests

`talk_keys::tests`: `a_key_plays_while_any_script_is_active`, `end_waits_two_idle_frames`, `a_melina_line_waits_for_the_mirror`.

## Proof from normal play

The next Roundtable talk: no same-frame line/END pairs, "received line" on the other game with no END until it ends;
the next mirrored Melina: lines started on the mirror.

## Still unknown

- Whether the two Roundtable scripts are one NPC or two (research 1).

## Implementation notes

Built 2026-12-09, NOT run in game (PORT item 166). Switches 218 `talk_key_owner` and 219 `talk_on_mirror` (stamp
`[defaults 2026-12-09h]`, since bumped to `i` by spec 10).

- Research 1 is a live question; owners are readable (the same lookup `boss_talk_local` uses), so the stop rule does not
  apply and decisions 1-5 are built. The probe `talk_sync: key {esd}/{block} has {n} scripts: owners [...]` answers it.
  Research 2: the relay start line ends `speaker present yes|no`.
- Pure parts in `unseamless-core/src/talk_keys.rs` (owner tags and wire words, `key_playing`, `end_due`, `melina_start`,
  the per-load script `Registry`, `Fold`).
- Deviations: the owner goes on the wire as a 5th field `e<entity>` / `o<order>` (an END then carries its line as the
  4th); a build 25 peer's lines (no owner) still match any script of the (ESD, block). ESD 3000 never gets an owner
  (decision 4 places her lines). The held END also goes after 0.25 s if the frame count stands still. Decision 2 and 3
  follow switch 218; decision 5 (folding) has no switch. "Both play it never from our start" is the listener following
  a talk this game started on that instance (or still replays) as started.
- `melina_mirror.rs` exposes `talk_target()` (her mirror's talk instance, and `COMING`: a SHOW pending or a mirror whose
  talk script was not seen yet). door_watch gained `frame_seq()`.
- Tests: `talk_keys::tests` (6, the spec's three among them); `talk_sync::echo_tests::two_scripts_of_one_key_send_no_end_while_one_plays`,
  `a_line_starts_on_the_owners_script`, `a_melina_line_starts_on_her_mirror`; `solo_rules` `talk_switches_sit_after_grace_unloaded_unusable`.
