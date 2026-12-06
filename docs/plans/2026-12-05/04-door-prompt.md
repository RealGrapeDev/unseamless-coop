# 04 - The missing "Open" prompt for the guest (P3): which branch the probe decides

Date: 2026-12-05. Game: ELDEN RING 2.7.2.0. All paths are relative to the repo root.
Nothing in this spec is to be built now. It says what 02's probes must show and which fix each answer leads to.
Evidence is labelled **live**, **static** or **inferred** as in 01.

Why no fix now: the static door research found no gate that refuses a guest's prompt in the base game, and no
moment in either session where a living guest stood at a loaded, unused, closed door with no prompt and the logs
could see it. Its "fix now" was empty. The one gate it did find (the spectate camera override) is already handled
in 01 (`spectate_camera_guard`).

## What is known

Live
- Build 19: the guest was never alive at a closed door. In the Chapel it came no closer than about 8 m before the
  host opened the exit (18:54:06 vs 18:54:08). In m18 it was dead and held from 18:55:09.82 to its reload at
  18:56:59.92, while the host opened the m18 door; then alive 9 s at a door already open, and it left by a map
  trip at 18:57:10.
- Test 3 (build 16): the guest stood at the Limgrave exit spot from 00:14:32 to 00:14:49. The host had opened it
  at 00:14:04 while the guest was far below. The game's own door use never reached the guest; the flag arrived only
  through flag_sync at 00:14:35.585 (`applied object flag 1042368540`). This is the one moment cause and symptom
  could meet.
- The door probe was blind: 0 "player in it" and 0 "verdict 1" lines on both games in both sessions (caps; 02
  repairs it). The doors actually opened were ObjAct doors, which door_watch never saw.

Static (2.7.2.0)
- The ObjAct prompt path reads only local state: the sub-manager's enable byte, the menu gate
  `[CSMenuMan]+0x1C == 0`, an idle-state word of the actor, the entry state (not 3 or 4), the reach test (geometry
  only), then the press check (the ObjActParam key requirement: a goods item in this game's inventory, or a
  SpEffect). None of them reads the session, the world owner, a chr type or the map owner.
- The actor is `0x140509040`: the spectate camera override (`WorldChrManDbg+0xB8`) when set, else this game's own
  player. While set, the guest's game looks for doors around the partner's character.
- The entry update's "network branch" is navmesh flagging (`CSWorldNvmManager`), not network.
- A press refusal shows a failure message after the prompt; it can never be "no prompt".
- The other game's door use is dropped silently when the receiving game has no matching sub-manager loaded
  (receiver loop `0x1405C4840`): no queue, no retry.
- A raw flag write (flag_sync, kind 6) does not move a loaded entry to "used"; the code would still offer the
  prompt. But a later press on such a door flips its flag OFF, on both games (the use's kind is "flag off", and the
  receiver applies it through the door state's set-value method).

## The branches

| branch | what the judge feared | static verdict | decided by |
| --- | --- | --- | --- |
| D1: entry state 3/4 on the guest only, written by a network branch | a hidden network rule | ruled out (there is no network write of the entry state) | nothing to decide |
| D2: the press refuses a chr-type-1 player | a base-game phantom rule | ruled out (no chr-type read; a refusal shows a message) | nothing to decide |
| D3: the finder never reaches the entries on the guest | a stale state | the camera override part is real and fixed in 01; a stale menu gate or idle word is possible, unseen | `objact_watch` H1 |
| D4: the door was not loaded on the guest when the host used it; only the raw flag arrived | a sync gap | premise supported (the drop is real); its symptom ("used, no prompt") is NOT what the code predicts, unless the load-time door setup or the param's invalid / greyout flags do it | `objact_watch` H1 walk, H5, the flag_sync line |
| D5: an EMEVD script door or lever (3[24]) whose own condition differs on the guest | a script condition | neither supported nor ruled out | `door_watch` repair, `script_watch` dumps |

## How 02's lines pick the branch

For each door the guest tries in the run (02's choreography steps 1, 3, 4):

1. Is there an `objact_watch` entry for that door on the guest's game (`entry ... handle ...`, or the per-load
   histogram counting it)?
   - No: the door's ObjAct group or asset is not loaded on the guest. -> D4 (if the host's game has it) or D3.
2. Does the finder line show the guest's own player as actor (`camera override none`), menu gate 0, idle word 0?
   - Override `other` while alive: 01's guard failed or a new path set it. -> fix in 01's code.
   - Menu gate or idle word not 0 while standing at the door: -> D3, find what holds that state.
3. Does `entry ... in reach yes (actor ... own yes)` appear, and does the finder's candidate become 1 with the
   door's ABP id?
   - In reach but never a candidate: the ActionButtonParam invalid / greyout flags or the entry state. Read the
     entry's state in the walk line; if it reads 3/4, see who wrote it (the use lines). -> D4 if it follows a raw
     flag, else H4 (02's second step).
4. A `press ... refused` line: a missing key item or SpEffect. Not multiplayer; tell the owner.
5. A host `use here` with no guest `use from the other game applied`, then flag_sync's `applied without this
   game's own door use arriving` at the door the guest stands at: -> D4.
6. A `door_watch: in region ... verdict 0` with `reached > 0`, on the guest only: -> D5, with that script's dump.

## The fix each branch leads to (built after the run, not now)

Each branch, when chosen, gets its own spec, its own live switch appended at the end (planned name
`guest_objacts`, default on, off = today) and one log line per decision.

- **D3 (menu gate or idle word)**: clear it where it is set, not in a door rule. A stale state left by boss_rules
  belongs in 01's code.
- **D4 (sync gap)**: on a guest, flag_sync does not write a peer's ObjAct (kind 6) flag into the session world while
  that door's entry is loaded here and unused. It writes it to the guest's own home world as today. The door stays
  usable; the guest opens it by hand, and the game's own use reaches the host, where the door is already open. If
  the entry is not loaded, today's write stays, so a later load draws the door open. Two reasons, both static: a
  raw flag does not open a loaded door here, and a later press would turn the flag off on both games.
  Line: `flag_sync: object flag {id} held: this game's door is still usable here`. Test:
  `a_peer_object_flag_is_held_while_the_door_is_usable_here`. Open point for that spec: a way to tell "loaded and
  unused" without calling the game (the objact_watch walk's table of entries by door flag is the candidate).
- **D5 (script condition)**: extend `solo_feel::interactive_event` for the one condition that differs, keeping the
  2009[6] / 2004[28] exclusion. Candidate already seen: 90005502's walk-in "entity 10000 is chr type 0/8" (the guest
  answered 0, the host 1). The owner's rule allows it; built only after the run shows a guest standing there with
  verdict 0.

## Owner decisions this branch needs (defaults in the README)

- A door the host opened while the guest was far away: the guest finds it open when the game's own use arrived;
  when it did not, closed but openable by hand (D4). Never closed with no prompt.
- When the guest opens a door first, it opens on the host's game too (the game's own use). Default yes.
- Walk-in doors that open "from this side" only for a host-type character: the guest may use them. Default yes,
  after the probe.

## Still unknown

- Which door the friend tried in build 19, and when (no line records an attempt).
- Whether the load-time door setup, or the param's invalid / greyout flags, make a raw-flagged loaded door show no
  prompt (the test-3 case is still unexplained statically).
- Whether the guest's change from chr type 1 to 0 at its death reload changes anything at doors (no ObjAct code
  reads the chr type; EMEVD scripts might).

## Implementation notes

