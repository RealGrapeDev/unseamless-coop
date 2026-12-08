# 02 - Combat Capabilities: Each Game Says What It Can Do (No Trials, No Rows)

Date: 2026-12-07. Game: ELDEN RING 2.7.2.0. All paths are relative to the repo root.
Nothing in this spec was built or run. Evidence labels as in 01.

**Replaces the earlier `02-combat-trials.md`** (the host's "Combat trials" rows, the session mode word, the "Vanilla
netcode" trial and the trial toasts are gone: owner ruling 1). What stays is the one part other specs still need: each
game's hello, so fast enemy sync (03) runs only when every game can take it, and parry claims (04, 05) only go to a
game that can read or apply them; a build 23 peer keeps vanilla. Built in build 24, after the fix batch
(docs/plans/2026-12-07c/), which adds no hello and uses progress kinds 51-61 only.

Source: this plan (the owner's rulings in the README; the judge's "B only when every peer is build 23+", now build 24+;
two critics).

Owner (ruling 1, standing): "I'm not gonna enable/disable any tests myself, make sure what we need is on for testing
please" and "I do not want to go into the file or edit any switches manually or have my partner do that either.
Please just include it in the patch."

## Goal

- Each game in a session tells the others, over the side channel, what it can do in build 24: take fast enemy sync,
  chase enemy copies with the floor, read claim logging words, send and apply parry claims.
- Fast enemy sync (03) runs only while **every** game in the session, this one included, has said it can take it
  (README open decision D2).
- Claims (04, 05) are sent only to a game that said it reads or applies them; per pair (README open decision D1).
- Nobody presses anything: no rows, no mode word from the host, no toasts. Each game decides from the hellos it hears.
- A build 23 peer (no hello) changes nothing: 03 stays off, 04 and 05 never send it anything, parries stay vanilla.

## What Is True Today

- Our side channel's `Progress` words (`crate::progress::report(kind, id, who)`) reach the partner within about 100-200
  ms (the 100 ms poll on each side) and are resent 4 times; a build 21-23 game logs `unknown progress kind N` (one warn
  per message) and ignores it (static, flag_sync.rs). The side channel is one link to one partner (static, coop.rs):
  with three or more players a game hears only that partner's hello.
- Build 22's clock ping (spec 04 B2) already has the pattern for an unanswered new kind: 3 tries, then every 5 minutes
  (`motion::clock::silent_tries`, `PINGS_BEFORE_QUIET`) (static).
- The session roster as Steam ids: `net_watch.rs` has a reader of the other players' Steam ids (`other_members()`,
  about line 897, private, read today only when a load word expires; the session manager's player list without the
  local player). `partner_motion.rs`'s `ROSTER_OTHERS` is only a yes/no "someone else is here" flag
  (static, our code).
- Load words: each game already tells its partner when it is in a load (net_watch's load words) (static, our code).

## Decisions

- **Hello** (`KIND_COMBAT_HELLO = 48`): each game, in a session, sends a capability mask after its own switches (a
  switched-off or not-installed feature is not offered):
  - bit 0 `FAST_ENEMY`: can send fast enemy sync and take it smoothly (a build 24 game with `fast_enemy_sync` on,
    spec 03's timer hook in, and its receiving side proven smooth by spec 03's research 4: the floor on and built, or
    the other path research 4 proved smooth; never neither);
  - bit 1 `ENEMY_FLOOR`: chases enemy copies with the two-frame floor (`smooth_enemy` on and built; for the logs, since
    `FAST_ENEMY` already requires the smooth side);
  - bit 2 `CLAIM_LOG`: reads and answers side-channel claim words and answer words (`parry_claim_watch` on and the hit
    hook in, spec 04);
  - bit 3 `PARRY_APPLY`: sends fast claims and applies the ones it receives (`parry_claims` on, the hit hook in, the
    carrier's receiver in and spec 05's apply built, and no claim refused `not in the apply task` this session; spec
    05).
  The hello is sent at the session's start, then every 10 s until a hello from the partner is heard, every 60 s after
  that. **A newly heard or changed hello is answered at once.** 3 unanswered tries = every 5 minutes; the count starts
  again on hearing any hello, at each session start and at each roster change. A game whose mask would be 0 sends no
  hello (exactly build 23).
- **Fresh**: a hello counts for 90 s after it was heard (the 60 s resend plus the side channel's resends and slack).
- **Every game** (for 03): this game's own mask has the bit, and every other roster member (net_watch's Steam-id
  roster) has a fresh hello with the bit. A roster member with no hello (a build 23 game, or a third player the side
  channel does not reach) makes it false, with the reason logged.
- **A pair** (for 04 and 05): this game's own mask has the bit and that peer's fresh hello has it.
- **Loads**: not this spec's business; spec 03 pauses on a load of this game or a heard partner; spec 05 refuses on
  the owner's own load (each spec says why).
- **Three or more players** (owner rule: nothing is blocked because it is multiplayer): pairs work for the games that
  hear each other (in build 24, the side-channel partners); "every game" is false while any roster member is unheard
  (README D2). Named for a later build: a side channel to every player.
- No `SessionAction`, no wire version bump, no overlay change, no toast: the logs say what runs and why.

## Research Before Code (read-only; PORT item 138)

1. **The roster as each game sees it**: `net_watch.rs`'s Steam-id roster reader (`other_members()`, made `pub(crate)`;
   the fix batch's spec 11 edits other parts of net_watch.rs only) called at most once a second from
   `combat_caps::tick()` (it is read today only when a load word expires: check it is cheap and safe to read every
   second, and on which thread), so "every game" is checked against the real roster, not only the side channel's
   partner. A roster change resets the hello count.
2. **Progress kind 48** still free when the spec is built (take the next free one if not). The fix batch uses 51-61
   only (its README reserves 48-50 for this plan); build 23's highest is 47.
3. **The side channel's sender identity**: that a progress word's sender maps to the same Steam id the roster reader
   gives (so a hello is matched to a roster member, and spec 05's sender check can use the same id).

## Changes

### `crates/unseamless-core/src/combat.rs` (01's file; pure)

```rust
pub mod caps { pub const FAST_ENEMY: u8 = 1; pub const ENEMY_FLOOR: u8 = 2; pub const CLAIM_LOG: u8 = 4;
               pub const PARRY_APPLY: u8 = 8; }
pub const HELLO_FRESH_MS: u64 = 90_000;
pub fn hello_text(caps: u8) -> String;   pub fn parse_hello(who: &str) -> Option<u8>
/// Hellos heard, by Steam id: mask and time. A new or changed one says "answer now".
pub struct Hellos { .. }  // heard(id, caps, now_ms) -> bool (answer now); fresh(id, now_ms) -> Option<u8>
/// Whether a capability holds for every game in the roster (this one included), or why not.
pub fn every_game(cap: u8, own: u8, roster: &[u64], hellos: &Hellos, now_ms: u64) -> Result<(), NotAll>
pub enum NotAll { OwnOff, NoOtherPlayer, Unheard(u64), Lacks(u64) }
/// Whether a capability holds between this game and one peer.
pub fn pair(cap: u8, own: u8, peer: u64, hellos: &Hellos, now_ms: u64) -> bool
/// The hello's send schedule: at start, every 10 s until heard, every 60 s after, every 5 minutes after 3 silent tries.
pub struct HelloClock { .. }
```

### `crates/unseamless-coop/src/combat_caps.rs` (new)

- `tick()` (game thread, once a frame; work every 250 ms): session start and end (the lobby Host or Client at protocol
  6 with another player in the roster, as build 22's B3 `Events::session`); the roster (research 1) at most once a
  second; this game's own mask from its switches and installed hooks; the hello per the schedule; the answers.
- Atomics read by 03, 04 and 05 on the game thread: `fast_enemy_ok()` (every game offers `FAST_ENEMY`, which a game
  offers only with a receiving side proven smooth: the floor on every game whose build relies on it, or the proven
  path; never neither), `claim_log_peer()` and `parry_apply_peer()` (the Steam id of the pair, or none).
- The progress dispatch: `KIND_COMBAT_HELLO` from any player, kept by Steam id with its time.
- At each boss fight's start, one line with what runs (both games).
- Session end: everything off at once.

### `crates/unseamless-coop/src/flag_sync.rs` (the progress dispatch)

- Kind 48 handed to `combat_caps` (no longer "unknown"): one arm appended after the fix batch's arms for 51-61, before
  the unknown-kind arm.

### `crates/unseamless-coop/src/net_watch.rs`

- `other_members()` made `pub(crate)` (no other change; read once a second at most by `combat_caps::tick()`).

### `crates/unseamless-coop/src/lib.rs` / `features/session_actions.rs`

- `mod combat_caps;` in `lib.rs`; its `tick()` in `features/session_actions.rs` `module_ticks` (where build 23 ticks
  its modules), before 03-05's and after the fix batch's entries.

### `docs/PORT-2.7.2.0.md`

- Item 138: the hello word, its schedule, the bits, the "every game" and "pair" rules, the research answers.

## Live Switches

None of its own. The hello is sent while any of `fast_enemy_sync` (181), `smooth_enemy` (182), `parry_claim_watch`
(183) or `parry_claims` (184) is on, and offers only what those switches and the installed hooks allow. Rolling back
any of them (a patch with its default off) takes its bit out of the hello.

## Log Lines

- `combat_caps: hello sent (can: {fast enemy sync, enemy floor, claim logging, parry claims|nothing})` (first time and
  on a change); `combat_caps: {tag} can: {...}` (first hello from a peer and on a change)
- `combat_caps: {tag} has not answered 3 hellos - asking every 5 minutes (an older build?)`
- `combat_caps: fast enemy sync {on|off} ({every game can|this game cannot|no other player|{tag} not heard|{tag}
  cannot})` (on a change)
- `combat_caps: parry claims with {tag} {on|off} ({both can|{tag} cannot|not heard})`; the same for claim logging
- `combat_caps: boss fight started: fast enemy sync {on|off}, parry claims with {tags|nobody}` (both games)

## Failure Paths (what the player sees)

- A build 23 partner: nothing new; 03 off, no claims; the log says `{tag} has not answered 3 hellos`.
- The side channel drops: after 90 s without a hello, 03 goes off and claims to that peer stop (vanilla parries); back
  on when a hello is heard again.
- Three players: claims between the games that hear each other; 03 off while a roster member is unheard (README D2).
- A switch rolled back on one game only (a patch mismatch): its hello stops offering the bit; the other game follows
  within one hello.
- Nothing here changes a fight by itself.

## Tests

`unseamless_core::combat::tests`
- `every_game_needs_each_roster_member_and_this_game` (and names the first one missing)
- `a_stale_hello_no_longer_counts`
- `a_third_player_without_a_hello_turns_every_game_off_but_leaves_the_pair`
- `a_pair_needs_the_bit_on_both_sides`
- `hello_words_round_trip_and_reject_junk`
- `a_new_or_changed_hello_is_answered_at_once_and_resets_the_quiet_count`
- `the_hello_clock_slows_after_three_silent_tries_and_restarts_at_a_roster_change`
- `a_mask_of_zero_sends_no_hello`

## One-Run Proof

Normal play, no test sheet (nothing toggled): within a second of the session's start both logs carry `hello sent` and
`{tag} can: fast enemy sync, enemy floor, claim logging, parry claims` (fewer if a research step stopped a spec);
`fast enemy sync on (every game can)` and `parry claims with {tag} on (both can)` follow on both games; each boss start
logs what runs. After a death or a load: no change in those lines (nothing pauses here).

Disproven by: no hello heard within 10 s while both games are in the session (the side channel or the kind), or a
roster member listed that is not in the session (research 1).

## PORT Item

- Item 138 (above).

## Not Doing / Still Unknown

Not doing
- No trial rows, no mode word, no toggles, no toasts (owner ruling 1).
- No new `SessionAction`, no wire version bump (a build 23 peer must keep linking).
- No side channel to every player in build 24 (named for a later build).

Still unknown
- Whether the roster reader is cheap enough once a second (research 1).
- How a third player's game will be reached (a later build's side channel to every player).

## Implementation Notes

Built 2026-12-07 in the combat copy (`re-output/par24/combat`), before specs 01 and 03-05 and without the fix batch;
NOT run in game. PORT item 138 records the research answers.

Research (read-only, our code; no game read was needed: this spec hooks and calls nothing in the game):
1. The roster: `net_watch::other_members()` walks the SDK's `CSSessionManager` player list through
   `sdk::with_instance` (empty when there is no instance) and keeps the non-local Steam ids: a handful of entries, no OS
   call. **Code fact against the spec**: it is not read "only when a load word expires"; build 22's clock ping reads it
   at most once a second and build 23's unread guard every 500 ms, both from `net_watch::tick` on the game thread.
   `combat_caps::tick()` (game thread, `module_ticks`) reads it at most once a second, in the world only. Made
   `pub(crate)`, nothing else in net_watch.rs changed (its doc line names the readers).
2. Kind 48 is free (build 23: 2-37, 40, 44-47; the fix batch 51-61, 48-50 reserved for this plan). Build 23 reaches
   its unknown-kind arm for 48 (the Melina, story and misfiled filters before the `match` test story kinds only): one
   warn per message, ignored.
3. The sender: `ProgressEvent.from` is the side channel's transport id, the Steam id steam.rs reads from the message's
   `SteamNetworkingIdentity`; the roster holds `base.steam_id`. The same 64-bit id (build 22's clock ping already
   matches its pongs against `other_members()` this way). No stop rule applied.

Deviations and choices (the code's facts and this copy's state):
- **Spec 01 is not in this copy**, so `unseamless-core/src/combat.rs` was created here holding spec 02's part only
  (`caps`, the hello words, `Offers` / `own_caps`, `hello_mask`, `Hellos`, `every_game` / `NotAll`, `pair` / `pair_why`
  / `Pair`, `HelloClock`; tests in `combat::tests`); the merge joins it with spec 01's part of the same file.
- **The mask comes from `combat::Offers`**, which `combat_caps::offers()` fills; each later spec sets its own fields
  (01 `hit_hook`; 03 `fast_enemy_sync`, `timer_hook`, `enemy_floor` or `smooth_without_floor`; 04 `claim_watch`; 05
  `parry_claims`, `claim_receiver`, `apply_point`, `apply_refused`). With none built, the mask is 0 and nothing is sent
  (exactly build 23); the logs still say why each part is off (`this game cannot`).
- **The quiet count is per member** (build 22's clock ping, which the spec names as the pattern): hearing a member's
  hello starts that member's count again (the spec's "on hearing any hello"; the same with two players), and the resend
  interval is the quickest any member needs, so a heard member always keeps its 60 s (with a quiet third player the
  partner's hello would otherwise go stale at 5 minutes).
- **A withdrawn mask is said once**: a game that offered something this session and whose mask drops to 0 (a rollback
  patch's switch read live) sends one `combat1 0` hello, so the others drop the bits at once instead of 90 s later. A
  game that never offered anything still sends nothing.
- **This game's own mask changing** (a switch read live, spec 05's refusal) sends a hello at once, like an answer.
- **A load** inside the session (lobby kept, protocol not 6) keeps everything and goes on with the last roster
  (hellos still sent; the roster is not read); a load before the session's first frame in the world waits.
- **Line budget**: every line is written on a change only, with a session safety cap of 400
  (`door_watch::take_line`, reset at each session start).
- **The boss fight line** also names the claim logging peer (`claim logging with {tag|nobody}`).
- **The hello's words** are `combat1 {mask}` (a version tag, so a later build can change them) and the id carries the
  mask too; bits a later build adds are dropped on reading.
- **Order with the fix batch**: its arms for 51-61 and its `module_ticks` entries are not in this copy; the arm for 48
  sits right before the unknown-kind arm and `combat_caps` last in `module_ticks` (after `privacy`), so the merge puts
  them after the fix batch's.
- A panic inside the work (none expected) turns every atomic off.

Review (2026-12-07, after the build; static, NOT run in game):
- Not done here, and not doable without the later specs or a game run: the hello carries nothing until specs 01 and
  03-05 fill in their `Offers` fields (each spec's own part); whether hellos reach the other game within 10 s is answered
  only by the next normal play's logs.
- **Fixed: a slow join read as an older build** (finding, minor). The host's session starts as soon as the guest is in
  its roster, while the guest says nothing until its first frame in the world; a join load over about 20 s used up the 3
  tries and the quiet line was written as the third hello went out, before it could be answered. Two deviations from
  the spec's count rule (the count still starts again at a session start, a roster change and a hello heard):
  - **A hello counts against a member only while its game is in the world as this game sees it**
    (`combat_caps::in_world`, read with the roster at most once a second through `show_players::copy_views()`): its
    character is in this game's player set and drawn, or hidden for an in-area warp (the session's fade list), or has
    been here 60 s (`HIDDEN_IN_WORLD_MS`: a copy the game left invisible must not keep an older build at the 10 s
    resend for good). A co-op copy is created hidden and drawn by its own game's "in the world" event (show_players'
    static research), so a guest still loading is not counted; hellos still go out to it every 10 s. During this
    game's own load nobody is counted.
  - **The quiet line waits for the answer window**: `HelloClock::newly_quiet` names a member once its third counted
    hello has gone 10 s unanswered (once per episode; again only after its count starts again), checked every 250 ms.
  - `HelloClock::sent` takes the members in the world and returns nothing. Tests:
    `combat::tests::a_member_still_loading_is_not_counted_and_is_named_quiet_only_after_its_third_answer_window`,
    `combat_caps::tests::a_member_is_in_the_world_once_its_copy_is_drawn_fading_or_here_a_minute`; the two clock tests
    above check the window too.

**Merged into build 24 (2026-12-07):** Kind 48 unchanged; the hello's `hit_hook` is `combat_watch::hooked()` with
`combat_watch` on, so `CLAIM_LOG` is offered with `parry_claim_watch`; `PARRY_APPLY` is never offered (spec 05 stopped).
The table's end (184 entries) and the final stamp `[defaults 2026-12-07u]` are pinned by the combat batch's
`parry_claim_watch_sits_after_smooth_enemy`; gates run on the merged tree (PORT item 138).
