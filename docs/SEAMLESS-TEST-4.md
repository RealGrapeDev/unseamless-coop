# Seamless test 4: doors, levers and graces for the guest (test 3 fixes)

Build 17: the fixes from docs/TEST-3-FIX-PLAN.md. Everything is switched on, on both PCs. You don't need to
change anything.

- **This PC (host):** `run\unseamless_launcher.exe`
- **The second PC (guest):** start Unseamless Co-op's launcher as usual. It updates itself at that start.

**Make new characters on both sides, with names you haven't used before** (the old "test5" carries leftover flags).
Tick what you see, or write a word if something is off. I read both games' logs afterwards.

## Nothing carried over

1. [ ] **A fresh world for the guest:** when the guest joins, every Chapel door the host hasn't opened is shut on
   both games.

## Doors, levers, lifts

2. [ ] **Chapel door:** the guest walks to a door the host hasn't opened. It shows "Open" and opens, and it is open
   on the host's game too.
3. [ ] **Stranded Graveyard door** (at the top, after the Grafted Scion): the guest opens it first. Open on both.
4. [ ] **Anything else by hand** (when it comes up): a lever, a lift, a chest. The guest can use it, and the host
   sees the result.

5a. [ ] **No white wall in the Stranded Graveyard:** the host opens the first door; the guest spawns in (not
   spectating). No white wall in the doorway, on either game. If one shows, stand at it for a few seconds.

## Graces

5. [ ] **A grace the host lit:** the host rests at a grace first (e.g. the Stranded Graveyard's). Then the guest
   walks up to it: it can **rest** there (and it is lit on the guest's own map afterwards, at home too).
6. [ ] **A grace nobody lit:** the guest touches it first and it lights. Then the host walks up
   to it and can rest there too.

## Fog walls

7. [ ] **Boss fog, the guest first:** the guest goes through a boss fog ("Traverse") before the host. The fight
   starts; then the host goes through too and joins it. Also try the usual way once: the host first, then the guest.
8. [ ] **Other fog walls** (no boss behind): the guest can go through on its own.

## Afterwards

Close both games through their launcher windows, so the logs are sent. The unticked items of test 3 still count;
tick them here in a word if they came up.
