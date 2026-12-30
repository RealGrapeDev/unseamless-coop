# 14 - Five rules of the exe that still treated the guest's body, spirits or runes as a visitor's

Date: 2026-12-28 (plan, two-player audit; part A built 2026-12-29). STATIC = bytes read; LIVE = a play log. Part A joins build 29, part
B is build 30.

Source: "Nothing should be blocked because it's multiplayer"; "the guest can do by hand everything the host can".

## What was true (STATIC, bytes read and unique)

1. **Hostile NPCs.** Type 0 is team 1, type 1 team 2 (first byte of the RoleParam row). In the relation table `0x143B2B3F0` rows 1 and 2
   differ only for teams 25-28 and 46: enemy or friend for the host, NEUTRAL for a helper. So hits (`0x1404449D0`), lock-on
   (`0x14051B8B0`) and the enemies' own search ignore the guest. Placed on team 27: 104 characters, 51 of them in m34_11 (Carian
   Study Hall), the evergaol bosses 1038410800 and 1053560800, the field invader 1043370740; scripts turn 185 more.
2. **Sacrificial Twig, Twiggy Cracked Tear.** `0x14065B710` reads them only for type 0 or 8. Our `guest_rune_drop` drops a type 1
   player's runes without asking it: the runes go, the twig stays.
3. **Spirit ashes.** AI target 82 (`0x1402C27F5`) is "the session host" in a party of two: a guest's spirit walks back to the HOST,
   breaking off its fight. Four sister places were patched under `spirit_ashes`, this one was missed.
4. **Random waits.** 1001[2] and its two frame forms start switched off on a guest whose event is shared, and end only with the
   host's copy; with the host elsewhere, never.
5. **Lost runes in a closed arena.** 2003[35] moves them only in the own world (`0x1405FCF70`).
6. **The type itself flips** (part B). LIVE, 35 of 35 guest loads: a join gives type 1, the guest's own death reload gives 0, and 0
   stays until the next join. That is why faults of this family came and went.

## Decisions, part A (built)

| what | place | original | becomes | switch |
| --- | --- | --- | --- | --- |
| spirit follows its summoner | `0x1402C27FD`, landmark `48 8B C8 E8 DE 7F 73 00 84 C0 74 E3` offset 3 | `E8 DE 7F 73 00` | `31 C0 0F 1F 00` | `spirit_ashes` |
| twig and tear read for a guest | `0x14065B74A`, landmark `39 28 74 1D 83 CB 02 48 8D 54 24 60 48 8B CF` offset 2 | `74` | `EB` | `guest_rune_drop` |
| lost runes moved | `0x1405FCFA7`, landmark `D6 03 00 00 E8 E4 E2 07 00 84 C0 0F 84` offset 4 | `E8 E4 E2 07 00` | `B0 01 0F 1F 00` | `guest_rune_drop` |
| random wait, seconds | `0x140576E8D`, landmark `00 48 8B C8 E8 3E 38 48 00 84 C0 74 0F` offset 4 | `E8 ..` | `31 C0 0F 1F 00` | `guest_random_waits` (259) |
| random wait, frames | `0x140576F04`, landmark `00 48 8B C8 E8 C7 37 48 00 84 C0 74 0F` offset 4 | `E8 ..` | same | same |
| random wait, real frames | `0x140576F6F`, landmark `00 48 8B C8 E8 5C 37 48 00 84 C0 74 0F` offset 4 | `E8 ..` | same | same |

- With random waits both games count; the first to end carries the other by message 0x31, which every member sends and reads.
- **Team: answered at its one source.** `0x140D4BEA0` turns a player's type and role into its team. A returning hook answers team 1 where
  the game says team 2 for type 1. Switch `guest_team_as_host` (260). Partners stay friends; every other team reads the same.
- **A script that only moves lost runes** (2003[35] and tests, nothing else) runs on the guest too, under `guest_rune_drop`:
  19002682, the Elden Beast's arena, which asked for the owner first.

## Decisions, part B (build 30, after 02, 04 and 06 have been seen working; NOT built)

One type for the whole session: after each load of a guest that stays (lobby Client, protocol 6, world type 1, no ceremony), when the own
type is not 1: the join's own two calls, `0x140A61B10()` and `0x1403F62F0(player, 1)`; the game's `0x140B08780` sends 0x0B by itself.
Not in 29: a steady type 1 makes the "going home" branch run at EVERY kill, so 02's lock release must be proven first. Considered
instead: type 0 all session. It would drop the enemies' two-player strength (the owner's choice), the invader's runes and the
copy's place in `0x14037E3F0`.

## Live switches

| name | index | default | off means |
| --- | --- | --- | --- |
| `guest_random_waits` | 259 | on | the guest's copy waits for the host's |
| `guest_team_as_host` | 260 | on | a helper's team, nobody to hostile NPCs; taken at the next body or type change |

Stamp `[defaults 2026-12-28n]`. The other three places are under their older switches.

## Lifecycle, failure paths, mixed builds

- Bytes differ: that place off, one warning.
- Nobody has type 1 alone, so solo play is unchanged; there is nothing to put back at a session's end.
- The team is the BODY's: the guest's own game and every game with its copy ask the same function. With a 27 partner the guest
  hits what ITS game lets it hit; the owner of the NPC checks too, so both need this build for the full effect.

## Log lines

`guest_body: a player's team hooked at ..`; `guest_body: a helper's body takes team 1 (the game: 2; type 1, role {r})` (40); `guest_body:
this guest's death keeps its runes (kind {k}: ..)`; `event 19002682: 'is this my world' answered as in solo ..`.

## Tests

`guest_body::tests` (core): `a_helper_is_on_the_owners_team`, `only_a_script_that_moves_lost_runes_is_each_players_own`;
`solo_rules::live_default_tests::the_guest_body_switches_sit_after_story_flags_kept`; check-source: the six landmarks (one match each), `ROLE_TEAM`, its
arity row.

## Implementation notes

Built 2026-12-29, not run in the game (PORT item 200).

- **The team is not written into RoleParam.** The plan wrote byte 0 of the helper rows for the session and put it back, then set each
  body's type again. All of that hangs on one function with two callers: the team step of the type setter (`0x1403F78C6`) and a player
  character's creation (`0x14050CA45`). A hook there needs no upkeep, no put-back and no second type call. (There are nine rows with
  team 2, not ten: 30001 is team 31 and stays.)
- **R1: nothing breaks.** Every read of a byte at +0x6C in the image and all 57 callers of the team getter `0x1403F1C90` were read: the team goes
  into the relation table, into the arena manager (type 13 only), or is compared with 21 (`0x140779820`) and 26 (`0x140772B78`). None asks
  for 1 or 2.
- **R2.** `0x1404449D0` compares both bodies' teams through the same table; it is called by the hit code of the game that tests the hit. Both
  games now read the same team for the guest.
- **R3: yes.** `0x140584FBA` compares the message's step with the event's and drops a late one.
- **Twig.** The death step's answer (+0xD8) is copied into the death state (`0x1405A4285`) and the drop step skips on it
  (`0x1405A9351`), so the one jump is enough. The script rule over the decode finds three runes-only scripts; two of them ask nothing.

## Open

No log shows a guest at a team 27 enemy. One visit to m34_11 settles it. Confidence: high for 2-5, medium-high for 1, medium for 6.
