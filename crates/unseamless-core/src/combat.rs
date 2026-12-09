//! Combat probes (docs/plans/2026-12-07/01-combat-probes.md, PORT item 137, live switch `combat_watch`): the pure
//! decisions behind the cdylib's `combat_watch.rs` and its part of `net_trace.rs` (log only).
//!
//! Static analysis of 2.7.2.0 (read-only; addresses and words only): every damage module's "receive a hit" method
//! (vtable slot 7, `0x140445650`; the player damage module's slot 7 `0x14044D130` ends in it except for two special
//! cases) sorts the victim and the attacker into categories (`0x14044A7F0`: 0 none, 1 this game's main player, 2 a
//! player character with a small event id, 3 / 4 a network player's character this game runs / does not run, 5 / 6 any
//! other character this game runs / does not run) and reads the game's own 7 x 7 table (victim x 7 + attacker) for what
//! to apply and send. The parry block of the hit test calls the parried character's slot 7 with the parry bytes set;
//! nothing is sent for a parry. The per-hit sends (0x0F, 0x15, 0x57, 0x1C) reach the per-member send on the thread of
//! the slot-7 call, inside it.
//!
//! Combat timing (docs/plans/2026-12-07/): the pure decisions of the combat batch.
//!
//! Spec 02 (`02-combat-capabilities.md`): each game in a session tells the others, over the side channel, what it can
//! do in build 24 (its "combat hello", progress kind 48): take fast enemy sync, chase enemy copies with the floor, read
//! claim logging words, send and apply parry claims. Fast enemy sync runs only while every game in the session offers
//! it (README decision D2); claims go only to a game that offers them, per pair (README decision D1). A build 23 peer
//! sends no hello, so it changes nothing. A game whose mask would be 0 sends no hello (exactly build 23).
//!
//! Spec 03 (`03-fast-enemy-sync.md`): whether the enemy sync timer check answers "due" for the 0x04 sender this frame
//! ([`enemy_sync_due`]), the load pause ([`load_near`]) and the expected gap between two records of one enemy
//! ([`expected_gap_frames`]).
//!
//! Spec 04 (`04-parry-claims-dry-run.md`): the parry claim logging (log only): the side-channel claim and answer words,
//! the owner's record of an enemy's last two seconds ([`Ring`]) for the lead and the hit counts, the owner line, and the
//! pure parts of spec 05's block it needs ([`FastClaim`], [`EnemyState`], [`Refuse`], [`state_check`]).

use std::collections::{HashMap, HashSet, VecDeque};

use crate::motion::EventStep;

/// Outside a boss fight, "in combat" lasts this long after a player's HP drop or a hit with a player (ms).
pub const COMBAT_MS: u64 = 10_000;
/// The message types traced one by one in combat (P3): the hit record, the hit on a character run elsewhere, poise, the
/// hit effect, throws, and four the plan names for the copies' animations and states. Never one of net_trace's per-frame
/// types.
pub const TRACE_TYPES: [u8; 8] = [0x0F, 0x15, 0x57, 0x1C, 0x12, 0x30, 0x46, 0x47];
/// The types a hit's own slot-7 call sends (research 7: the hit record, the hit on a character run elsewhere, poise, the
/// hit effect). Only these are a hit's "sent"; any other send seen while a hit is open is listed apart.
pub const HIT_SEND_TYPES: [u8; 4] = [0x0F, 0x15, 0x57, 0x1C];
/// The hit records (a hit on another game's character): a send or read of one opens the combat window too, so the
/// first hit of a field fight is traced on both games (review of spec 01).
pub const HIT_RECORD_TYPES: [u8; 2] = [0x0F, 0x15];
/// The enemies watched closely (P4, P6, P7) at most.
pub const COMBAT_SET_MAX: usize = 8;
/// The gaps of an enemy's 0x04 records are summed up over this window (ms).
pub const GAP_WINDOW_MS: u64 = 5_000;

/// Whether a player character's event id (PlayerGameData +8) is in the small range the game's own "special player"
/// test accepts (1 to 9997; the test also needs the character not to be this game's main player).
pub fn special_event_id(id: i32) -> bool {
    (id as u32).wrapping_sub(1) <= 0x270C
}

/// Whether a player character's event id is a network player's (10,000,000 to 10,000,039, the game's own test).
pub fn player_event_id(id: i32) -> bool {
    (id as u32).wrapping_sub(10_000_000) <= 0x27
}

/// The game's character category for a hit (0 none, 1 main player, 2 special, 3 / 4 a network player's character this
/// game runs / does not run, 5 / 6 any other character this game runs / does not run), from what a probe reads:
/// `present` (a character at all), `main` (this game's main player), `special` / `player` (a player character whose event
/// id passes [`special_event_id`] / [`player_event_id`]), `runs_here` (this game runs it). In the game's order: main
/// first, then special, then player.
pub fn category(present: bool, main: bool, special: bool, player: bool, runs_here: bool) -> u8 {
    match (present, main, special, player) {
        (false, ..) => 0,
        (true, true, ..) => 1,
        (true, false, true, _) => 2,
        (true, false, false, true) => {
            if runs_here {
                3
            } else {
                4
            }
        }
        _ => {
            if runs_here {
                5
            } else {
                6
            }
        }
    }
}

/// The game's table index for a hit (victim x 7 + attacker), when both categories are in range.
pub fn table_index(victim: u8, attacker: u8) -> Option<usize> {
    (victim < 7 && attacker < 7).then_some(usize::from(victim) * 7 + usize::from(attacker))
}

/// In combat: a boss fight on, or within [`COMBAT_MS`] of a player's HP drop or a hit with a player (`last_hit_ms`, the
/// same clock as `now_ms`).
pub fn in_combat(fight: bool, now_ms: u64, last_hit_ms: Option<u64>) -> bool {
    fight || last_hit_ms.is_some_and(|h| now_ms.saturating_sub(h) <= COMBAT_MS)
}

/// The enemies touched by a hit with a player: the [`COMBAT_SET_MAX`] newest, each forgotten [`COMBAT_MS`] after its last
/// touch.
#[derive(Debug, Clone, Default)]
pub struct CombatSet {
    /// (handle, last touch ms), newest touch last.
    entries: Vec<(u64, u64)>,
}

impl CombatSet {
    pub const fn new() -> Self {
        Self { entries: Vec::new() }
    }

    /// `handle` was touched at `now_ms`: it becomes the newest; the oldest goes when the set is full.
    pub fn touch(&mut self, handle: u64, now_ms: u64) {
        self.entries.retain(|e| e.0 != handle);
        if self.entries.len() >= COMBAT_SET_MAX {
            self.entries.remove(0);
        }
        self.entries.push((handle, now_ms));
    }

    /// The handles touched within [`COMBAT_MS`], newest last; the older ones are forgotten.
    pub fn active(&mut self, now_ms: u64) -> impl Iterator<Item = u64> + '_ {
        self.entries.retain(|e| now_ms.saturating_sub(e.1) <= COMBAT_MS);
        self.entries.iter().map(|e| e.0)
    }

    pub fn contains(&self, handle: u64, now_ms: u64) -> bool {
        self.entries.iter().any(|e| e.0 == handle && now_ms.saturating_sub(e.1) <= COMBAT_MS)
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

/// A line budget: at most `per_second` a second and `per_scope` a scope (a boss fight while one is on, else a load: the
/// caller starts a new scope at a fight's start and at each load's end), then one cap line for that scope; and a session
/// safety cap of ten scopes' worth, then one cap line and nothing more.
#[derive(Debug, Clone)]
pub struct LineBudget {
    per_second: u32,
    per_scope: u32,
    second: u64,
    in_second: u32,
    in_scope: u32,
    scope_capped: bool,
    total: u32,
    session_capped: bool,
}

impl LineBudget {
    pub const fn new(per_second: u32, per_scope: u32) -> Self {
        Self { per_second, per_scope, second: u64::MAX, in_second: 0, in_scope: 0, scope_capped: false, total: 0, session_capped: false }
    }

    /// The session safety cap: ten scopes' worth.
    pub fn session_max(&self) -> u32 {
        self.per_scope.saturating_mul(10)
    }

    pub fn per_scope(&self) -> u32 {
        self.per_scope
    }

    /// Whether the last cap was the session's (for the cap line's words).
    pub fn session_full(&self) -> bool {
        self.session_capped
    }

    /// A new scope (a fight began, a load ended): its lines count from 0.
    pub fn new_scope(&mut self) {
        self.in_scope = 0;
        self.scope_capped = false;
    }

    /// One line at `now_ms` (any monotonic ms).
    pub fn take(&mut self, now_ms: u64) -> EventStep {
        if self.session_capped {
            return EventStep::Quiet;
        }
        if self.in_scope >= self.per_scope {
            if self.scope_capped {
                return EventStep::Quiet;
            }
            self.scope_capped = true;
            return EventStep::Cap;
        }
        if self.total >= self.session_max() {
            self.session_capped = true;
            return EventStep::Cap;
        }
        let second = now_ms / 1000;
        if second != self.second {
            self.second = second;
            self.in_second = 0;
        }
        if self.in_second >= self.per_second {
            return EventStep::Quiet;
        }
        self.in_second += 1;
        self.in_scope += 1;
        self.total += 1;
        EventStep::Write
    }
}

/// The arrival times of one enemy's records: the gaps between them over the last [`GAP_WINDOW_MS`].
#[derive(Debug, Clone, Default)]
pub struct Gaps {
    times: Vec<u64>,
}

impl Gaps {
    /// One record arrived at `at_ms`.
    pub fn note(&mut self, at_ms: u64) {
        self.times.retain(|t| at_ms.saturating_sub(*t) <= GAP_WINDOW_MS);
        if self.times.len() >= 512 {
            self.times.remove(0);
        }
        self.times.push(at_ms);
    }

    /// Over the window ending at `now_ms`: (median gap, longest gap, records) in ms; `None` with fewer than two records.
    pub fn summary(&self, now_ms: u64) -> Option<(u64, u64, usize)> {
        let fresh: Vec<u64> = self.times.iter().copied().filter(|t| now_ms.saturating_sub(*t) <= GAP_WINDOW_MS).collect();
        if fresh.len() < 2 {
            return None;
        }
        let mut gaps: Vec<u64> = fresh.windows(2).map(|w| w[1].saturating_sub(w[0])).collect();
        gaps.sort_unstable();
        Some((gaps[gaps.len() / 2], *gaps.last().unwrap_or(&0), fresh.len()))
    }

    pub fn clear(&mut self) {
        self.times.clear();
    }
}

/// One thread's open hits, keyed by the stack pointer at the hit function's entry (the stack grows down: code inside a
/// call runs below its entry's stack pointer). An event at a stack pointer at or above an open hit's entry means that hit
/// has returned; a send belongs to the innermost hit still open. A nested slot-7 call neither steals nor loses the outer
/// hit's sends.
#[derive(Debug, Clone)]
pub struct HitStack<T> {
    open: Vec<(u64, T)>,
}

impl<T> Default for HitStack<T> {
    fn default() -> Self {
        Self { open: Vec::new() }
    }
}

impl<T> HitStack<T> {
    /// The hits that have returned by the time of an event at `rsp` (closed, outermost last).
    pub fn settle(&mut self, rsp: u64) -> Vec<T> {
        let mut closed = Vec::new();
        while self.open.last().is_some_and(|(at, _)| *at <= rsp) {
            if let Some((_, hit)) = self.open.pop() {
                closed.push(hit);
            }
        }
        closed
    }

    /// A hit's entry at `rsp`: the hits it shows to have returned are closed and given back; it opens.
    pub fn enter(&mut self, rsp: u64, hit: T) -> Vec<T> {
        let closed = self.settle(rsp);
        self.open.push((rsp, hit));
        closed
    }

    /// A send at `rsp`: the returned hits are given back; the innermost hit still open takes the send (`attach`).
    pub fn send(&mut self, rsp: u64, attach: impl FnOnce(&mut T)) -> Vec<T> {
        let closed = self.settle(rsp);
        if let Some((_, hit)) = self.open.last_mut() {
            attach(hit);
        }
        closed
    }

    /// The hits known to have returned (`returned`: the entry's return-address slot no longer holds its return address),
    /// with every hit inside them (a hit opened inside a call that has returned has returned too), innermost first.
    pub fn close_returned(&mut self, returned: impl Fn(&T) -> bool) -> Vec<T> {
        let Some(from) = self.open.iter().position(|(_, hit)| returned(hit)) else { return Vec::new() };
        let mut closed: Vec<T> = self.open.drain(from..).map(|(_, hit)| hit).collect();
        closed.reverse();
        closed
    }

    /// Every open hit for which `done` says so, outermost first (the caller's frame end).
    pub fn drain_where(&mut self, done: impl Fn(&T) -> bool) -> Vec<T> {
        let mut out = Vec::new();
        let mut kept = Vec::new();
        for (at, hit) in self.open.drain(..) {
            if done(&hit) {
                out.push(hit);
            } else {
                kept.push((at, hit));
            }
        }
        self.open = kept;
        out
    }

    pub fn len(&self) -> usize {
        self.open.len()
    }

    pub fn is_empty(&self) -> bool {
        self.open.is_empty()
    }
}

/// The game's enemy position message 0x04 (reader `0x1404E2A70`, record writer `0x140CA9800`): a record count (one byte,
/// at least 1), then per record a character's network handle (u32, u16, u8: the handle's first word, and its second word
/// as the u16 shifted left by 3 or the u8), 12 bytes (packed position and rotation, a word whose low 16 bits are a signed
/// short), and 16 bytes more when that short is not negative. Each record's handle as the 8 bytes the game keeps (first
/// word low); `None` when the walk does not end exactly at the message's length.
pub fn walk_sync_records(msg: &[u8]) -> Option<Vec<u64>> {
    let (&count, mut rest) = msg.split_first()?;
    if count == 0 {
        return None;
    }
    let mut out = Vec::with_capacity(usize::from(count));
    for _ in 0..count {
        if rest.len() < 7 + 12 {
            return None;
        }
        let first = u32::from_le_bytes([rest[0], rest[1], rest[2], rest[3]]);
        let high = u16::from_le_bytes([rest[4], rest[5]]);
        let low = rest[6];
        let second = (u32::from(high) << 3) | u32::from(low);
        let short = i16::from_le_bytes([rest[7 + 8], rest[7 + 9]]);
        let len = if short >= 0 { 7 + 12 + 16 } else { 7 + 12 };
        if rest.len() < len {
            return None;
        }
        out.push(u64::from(first) | (u64::from(second) << 32));
        rest = &rest[len..];
    }
    rest.is_empty().then_some(out)
}

/// The in-set index of a character in a plain character set (static analysis: the set's handle-to-index method masks the
/// composite handle the network sync builds: `((x & m1) << s1) | bit 28 | (index & m2)`, with the kind-1 mask `m2`), when
/// the run-time masks leave the index bits apart from the other parts; else `None`.
pub fn plain_set_index(index_bits: u32, m1: u32, s1: u32, m2: u32) -> Option<u32> {
    let shifted = if s1 < 32 { m1.checked_shl(s1).unwrap_or(0) } else { 0 };
    if m2 == 0 || m2 & (shifted | 0xF000_0000) != 0 || shifted & 0xF000_0000 != 0 {
        return None;
    }
    Some(index_bits & m2)
}

/// The in-set index of a character in an open-field set (static analysis: a sorted table of (composite handle, index)
/// searched by the composite the network sync builds), by reads only: the one entry of kind 1 whose high word is the
/// character's first handle word and whose masked low bits are its index bits. `key_at(i)` reads entry `i`; `None` when
/// no entry or more than one matches.
pub fn open_field_find(count: usize, key_at: impl Fn(usize) -> Option<(u64, u32)>, high: u32, index_bits: u32, m2: u32) -> Option<u32> {
    if m2 == 0 {
        return None;
    }
    let mut found = None;
    for i in 0..count {
        let (key, value) = key_at(i)?;
        let low = key as u32;
        if (key >> 32) as u32 == high && low >> 28 == 1 && low & m2 == index_bits & m2 {
            if found.is_some() {
                return None;
            }
            found = Some(value);
        }
    }
    found
}

/// The capability bits of a hello.
pub mod caps {
    /// Can send fast enemy sync and take it smoothly (spec 03).
    pub const FAST_ENEMY: u8 = 1;
    /// Chases enemy copies with the two-frame floor (spec 03; for the logs, `FAST_ENEMY` already needs a smooth side).
    pub const ENEMY_FLOOR: u8 = 2;
    /// Reads and answers side-channel claim words and answer words (spec 04).
    pub const CLAIM_LOG: u8 = 4;
    /// Sends fast parry claims and applies the ones it receives (spec 05).
    pub const PARRY_APPLY: u8 = 8;
    /// One parry verdict (docs/plans/2026-12-08/05-one-parry-verdict.md): this game leaves a partner's parries of the
    /// enemies it runs to that partner's own game (its copy-parries are suppressed) and applies the partner's claim words
    /// itself. Build 24's [`ALL`] is 15, so a build 24 game drops this bit from a hello and never offers it.
    pub const PARRY_SOLE: u8 = 16;
    /// Runs a boss intro by its walker: takes the intro notice, the skip and phase words, the boss-start list and the
    /// host-far hold (docs/plans/2026-12-08/04-boss-intro-by-the-walker.md decision 12).
    pub const INTRO_WALKER: u8 = 32;
    /// docs/plans/2026-12-09b/05 (switch `parry_two_requests`): this game applies a `claim2` word's reaction (the parried
    /// copy's pending reaction). Build 26's [`ALL`] is 63, so a build 26 game drops this bit from a hello; a parrier sends
    /// `claim2` only when every other game offers it.
    pub const PARRY_REACTION: u8 = 64;
    /// Every bit this build knows; a later build's bits are ignored.
    pub const ALL: u8 = FAST_ENEMY | ENEMY_FLOOR | CLAIM_LOG | PARRY_APPLY | PARRY_SOLE | INTRO_WALKER | PARRY_REACTION;

    /// The log words of a mask: "fast enemy sync, enemy floor, claim logging, parry claims, one parry verdict" or
    /// "nothing".
    pub fn names(mask: u8) -> String {
        let words: Vec<&str> = [
            (FAST_ENEMY, "fast enemy sync"),
            (ENEMY_FLOOR, "enemy floor"),
            (CLAIM_LOG, "claim logging"),
            (PARRY_APPLY, "parry claims"),
            (PARRY_SOLE, "one parry verdict"),
            (INTRO_WALKER, "intro by the walker"),
            (PARRY_REACTION, "parry reaction"),
        ]
        .iter()
        .filter(|(bit, _)| mask & bit != 0)
        .map(|(_, word)| *word)
        .collect();
        if words.is_empty() { "nothing".to_string() } else { words.join(", ") }
    }
}

/// A hello counts this long after it was heard (ms): the 60 s resend plus the side channel's resends and slack.
pub const HELLO_FRESH_MS: u64 = 90_000;
/// The hello's resend while a roster member has not been heard (ms).
pub const HELLO_UNHEARD_EVERY_MS: u64 = 10_000;
/// The hello's resend while every roster member is heard (ms).
pub const HELLO_EVERY_MS: u64 = 60_000;
/// The hello's resend to a member that left [`HELLOS_BEFORE_QUIET`] hellos unanswered (an older build: it logs one
/// line per unknown word) (ms).
pub const HELLO_QUIET_EVERY_MS: u64 = 300_000;
pub const HELLOS_BEFORE_QUIET: u32 = 3;

/// The words of a hello (the `who` of its progress word): a version tag and the mask. A build 23 game logs this text in
/// its `unknown progress kind` line, so it names no player.
pub fn hello_text(caps: u8) -> String {
    format!("combat1 {caps}")
}

/// A hello's mask, or `None` for anything else. Bits a later build adds are dropped (this build cannot use them).
pub fn parse_hello(who: &str) -> Option<u8> {
    let mut parts = who.split_whitespace();
    if parts.next()? != "combat1" {
        return None;
    }
    let mask: u8 = parts.next()?.parse().ok()?;
    parts.next().is_none().then_some(mask & caps::ALL)
}

/// What this game can offer, from its own switches and installed hooks (each spec of the batch fills in its part;
/// a feature not built is `false`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Offers {
    /// Live switch `fast_enemy_sync` on (spec 03).
    pub fast_enemy_sync: bool,
    /// Spec 03's timer hook installed.
    pub timer_hook: bool,
    /// Live switch `smooth_enemy` on and its floor built (spec 03).
    pub enemy_floor: bool,
    /// Enemy copies proven smooth at 60 records a second without the floor (spec 03's research 4, the other path).
    pub smooth_without_floor: bool,
    /// Live switch `parry_claim_watch` on (spec 04).
    pub claim_watch: bool,
    /// Spec 01's hit hook installed.
    pub hit_hook: bool,
    /// Live switch `parry_claims` on (spec 05).
    pub parry_claims: bool,
    /// Spec 05's receiver of the fast claim installed.
    pub claim_receiver: bool,
    /// Spec 05's apply point installed.
    pub apply_point: bool,
    /// A claim was refused `not in the apply task` this session (spec 05): no longer offered.
    pub apply_refused: bool,
    /// Live switch `intro_by_walker` on and boss_intro's bank-2002 hook installed (spec 2026-12-08/04).
    pub intro_walker: bool,
    /// Plan 2026-12-08/05: the enemy slot-9 hook that suppresses a sole partner's copy-parries is installed.
    pub sole_hook: bool,
    /// Plan 2026-12-08/05: the apply point (the 0x0F remote-hit receive's entry hook) is installed.
    pub sole_apply: bool,
    /// Plan 2026-12-08/05: the automatic breaker tripped this session ([`Breaker`]): no longer offered.
    pub sole_tripped: bool,
    /// docs/plans/2026-12-09b/05: live switch `parry_two_requests` on (the apply uses a `claim2` word's reaction).
    pub parry_reaction: bool,
}

/// This game's own mask (pure): only what its switches and installed hooks allow. `FAST_ENEMY` needs a receiving side
/// proven smooth: the floor, or the proven path; never neither.
pub fn own_caps(o: Offers) -> u8 {
    let mut mask = 0;
    if o.fast_enemy_sync && o.timer_hook && (o.enemy_floor || o.smooth_without_floor) {
        mask |= caps::FAST_ENEMY;
    }
    if o.enemy_floor {
        mask |= caps::ENEMY_FLOOR;
    }
    if o.claim_watch && o.hit_hook {
        mask |= caps::CLAIM_LOG;
    }
    if o.parry_claims && o.hit_hook && o.claim_receiver && o.apply_point && !o.apply_refused {
        mask |= caps::PARRY_APPLY;
    }
    if o.intro_walker {
        mask |= caps::INTRO_WALKER;
    }

    // Plan 2026-12-08/05: the claim words carry the claims (claim logging's switch and the hit hook), the slot-9 hook
    // suppresses, the apply point applies; the breaker withdraws it for the session.
    if o.parry_claims && o.claim_watch && o.hit_hook && o.sole_hook && o.sole_apply && !o.sole_tripped {
        mask |= caps::PARRY_SOLE;
        // docs/plans/2026-12-09b/05: the claimed reaction rides on one parry verdict's apply.
        if o.parry_reaction {
            mask |= caps::PARRY_REACTION;
        }
    }
    mask
}

/// The mask to send now, if any (pure): this game's own mask; a mask of 0 sends nothing, except once after this
/// session offered something (`offered`), so the other games drop the withdrawn bits at once instead of 90 s later.
pub fn hello_mask(own: u8, offered: bool) -> Option<u8> {
    (own != 0 || offered).then_some(own)
}

/// The hellos heard, by Steam id: the mask and when (ms on this game's monotonic clock).
#[derive(Debug, Clone, Default)]
pub struct Hellos {
    by_id: HashMap<u64, (u8, u64)>,
}

impl Hellos {
    /// A hello from `id`; true when it is new (none fresh before) or changed: answer it at once.
    pub fn heard(&mut self, id: u64, caps: u8, now_ms: u64) -> bool {
        let new = self.fresh(id, now_ms) != Some(caps);
        self.by_id.insert(id, (caps, now_ms));
        new
    }

    /// The mask of `id`'s hello if it is fresh ([`HELLO_FRESH_MS`]).
    pub fn fresh(&self, id: u64, now_ms: u64) -> Option<u8> {
        self.by_id.get(&id).filter(|(_, at)| now_ms.saturating_sub(*at) <= HELLO_FRESH_MS).map(|(c, _)| *c)
    }

    pub fn clear(&mut self) {
        self.by_id.clear();
    }

    /// Forget `id`'s hello (a member that left the roster: if it comes back, its game may be another build, so it is
    /// unheard until it says hello again; spec 03 review).
    pub fn forget(&mut self, id: u64) {
        self.by_id.remove(&id);
    }
}

/// Why a capability does not hold for every game of the session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotAll {
    /// This game does not offer it.
    OwnOff,
    /// The roster holds no other player.
    NoOtherPlayer,
    /// This roster member has no fresh hello (a build 23 game, a third player the side channel does not reach, or a
    /// link quiet for 90 s).
    Unheard(u64),
    /// This roster member's fresh hello does not offer it.
    Lacks(u64),
}

/// Whether a capability holds for every game in the roster, this one included, or the first reason it does not (pure;
/// `roster` = the other players, in the roster's order).
pub fn every_game(cap: u8, own: u8, roster: &[u64], hellos: &Hellos, now_ms: u64) -> Result<(), NotAll> {
    if own & cap == 0 {
        return Err(NotAll::OwnOff);
    }
    if roster.is_empty() {
        return Err(NotAll::NoOtherPlayer);
    }
    for &m in roster {
        match hellos.fresh(m, now_ms) {
            None => return Err(NotAll::Unheard(m)),
            Some(c) if c & cap == 0 => return Err(NotAll::Lacks(m)),
            Some(_) => {}
        }
    }
    Ok(())
}

/// A capability between this game and one peer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pair {
    /// Both games offer it.
    Both,
    /// This game does not offer it.
    OwnOff,
    /// The peer's fresh hello does not offer it.
    PeerLacks,
    /// No fresh hello from the peer.
    Unheard,
}

/// [`pair`] with its reason (pure).
pub fn pair_why(cap: u8, own: u8, peer: u64, hellos: &Hellos, now_ms: u64) -> Pair {
    if own & cap == 0 {
        return Pair::OwnOff;
    }
    match hellos.fresh(peer, now_ms) {
        None => Pair::Unheard,
        Some(c) if c & cap == 0 => Pair::PeerLacks,
        Some(_) => Pair::Both,
    }
}

/// Whether a capability holds between this game and one peer (pure): this game's own mask has the bit and that peer's
/// fresh hello has it.
pub fn pair(cap: u8, own: u8, peer: u64, hellos: &Hellos, now_ms: u64) -> bool {
    pair_why(cap, own, peer, hellos, now_ms) == Pair::Both
}

/// A load on this game or another (its load word) pauses fast enemy sync, and for this long after it ends (ms): a
/// loading game reads no 0x04 (its per-member read refuses type 4 outside protocol 6, PORT item 139), so its queue would
/// collect five times today's records.
pub const LOAD_TAIL_MS: u64 = 2_000;

/// Whether the enemy sync timer check answers "due" for the 0x04 sender this frame (pure): every game can take it, no
/// load near, the call from the sender's site (a running pass is never restarted by the game itself, research 2).
pub fn enemy_sync_due(every_game_ok: bool, load_near: bool, from_sender: bool) -> bool {
    every_game_ok && !load_near && from_sender
}

/// The expected gap, in frames, between two records of one enemy: ceil(n / limit), at least 1 (pure). A limit of 0 (not
/// read) counts as no limit.
pub fn expected_gap_frames(dirty: u32, limit: u32) -> u32 {
    if limit == 0 { 1 } else { dirty.div_ceil(limit).max(1) }
}

/// Whether a load is near (pure): one runs now (`loading_now`), or the last frame one was seen (`last_seen_ms`, on the
/// same clock as `now_ms`) is less than [`LOAD_TAIL_MS`] ago.
pub fn load_near(loading_now: bool, last_seen_ms: Option<u64>, now_ms: u64) -> bool {
    loading_now || last_seen_ms.is_some_and(|at| now_ms.saturating_sub(at) < LOAD_TAIL_MS)
}

/// The hello's send schedule: at once at the start (and after [`HelloClock::restart`]); every 10 s while a roster
/// member is unheard; every 60 s while every member is heard; a member that left [`HELLOS_BEFORE_QUIET`] hellos
/// unanswered is asked only every 5 minutes. The schedule is the quickest any member needs (a heard member always keeps
/// its 60 s, so its hello never goes stale). Counts are per member (build 22's clock ping, `motion::clock`): hearing a
/// member's hello starts its count again; a session start or a roster change starts every count again.
///
/// A hello counts against a member only while that member's game is in the world as this game sees it (`here`: a guest
/// still in its join load cannot answer, so a long join never reads as an older build), and the member is named quiet
/// only once the last of its [`HELLOS_BEFORE_QUIET`] hellos has had its answer window ([`HELLO_UNHEARD_EVERY_MS`])
/// unanswered ([`HelloClock::newly_quiet`]; review finding 2026-12-07: the line was written as the third hello went
/// out).
#[derive(Debug, Clone, Default)]
pub struct HelloClock {
    last_sent: Option<u64>,
    /// Per member: unanswered hellos counted since its count last started, and when the last of them went out.
    tries: HashMap<u64, (u32, u64)>,
    /// Members already named quiet since their count last started (one line each).
    quiet_said: HashSet<u64>,
}

impl HelloClock {
    /// A session start or a roster change: send at once, every count from 0.
    pub fn restart(&mut self) {
        self.last_sent = None;
        self.tries.clear();
        self.quiet_said.clear();
    }

    /// A hello heard from `id`: its count from 0.
    pub fn heard(&mut self, id: u64) {
        self.tries.remove(&id);
        self.quiet_said.remove(&id);
    }

    /// Unanswered hellos sent to `id` since its count last started.
    pub fn tries(&self, id: u64) -> u32 {
        self.tries.get(&id).map_or(0, |&(n, _)| n)
    }

    /// The resend interval now (ms): the quickest any roster member needs.
    pub fn every_ms(&self, roster: &[u64], hellos: &Hellos, now_ms: u64) -> u64 {
        roster
            .iter()
            .map(|&m| {
                if hellos.fresh(m, now_ms).is_some() {
                    HELLO_EVERY_MS
                } else if self.tries(m) >= HELLOS_BEFORE_QUIET {
                    HELLO_QUIET_EVERY_MS
                } else {
                    HELLO_UNHEARD_EVERY_MS
                }
            })
            .min()
            .unwrap_or(HELLO_UNHEARD_EVERY_MS)
    }

    /// Whether a hello is due by the schedule (an answer to a new or changed hello is sent whatever this says).
    pub fn due(&self, roster: &[u64], hellos: &Hellos, now_ms: u64) -> bool {
        self.last_sent.is_none_or(|last| now_ms.saturating_sub(last) >= self.every_ms(roster, hellos, now_ms))
    }

    /// A hello was sent: the count of each unheard member whose game is in the world (`here`) goes up; a member still
    /// loading is not counted (it cannot answer yet).
    pub fn sent(&mut self, roster: &[u64], here: &[u64], hellos: &Hellos, now_ms: u64) {
        self.last_sent = Some(now_ms);
        for &m in roster.iter().filter(|&&m| here.contains(&m) && hellos.fresh(m, now_ms).is_none()) {
            let t = self.tries.entry(m).or_insert((0, now_ms));
            *t = (t.0.saturating_add(1), now_ms);
        }
    }

    /// The members to name quiet now, once each until their count starts again: still unheard, with
    /// [`HELLOS_BEFORE_QUIET`] hellos counted and the last of them unanswered for its answer window
    /// ([`HELLO_UNHEARD_EVERY_MS`]), in the roster's order.
    pub fn newly_quiet(&mut self, roster: &[u64], hellos: &Hellos, now_ms: u64) -> Vec<u64> {
        let mut quiet = Vec::new();
        for &m in roster {
            let Some(&(n, last)) = self.tries.get(&m) else { continue };
            if n >= HELLOS_BEFORE_QUIET
                && now_ms.saturating_sub(last) >= HELLO_UNHEARD_EVERY_MS
                && hellos.fresh(m, now_ms).is_none()
                && self.quiet_said.insert(m)
            {
                quiet.push(m);
            }
        }
        quiet
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Spec 04 (`04-parry-claims-dry-run.md`, PORT item 140): parry claim logging, log only. Every parry claim on both games:
// sent, received, applied or refused with the state reason, the lead (a number, never a decision), whether the owner's
// own game also parried that swing, the hits that enemy landed since its animation began, the boss's target, and the
// parrier's copy around the claim. The pure parts of spec 05's block that it needs (`FastClaim`, `EnemyState`,
// `Refuse`, `state_check`) are written here, as spec 05 lists them: they exist whether or not spec 05's apply is built.

/// The owner's record keeps this long of each enemy, and its own parries this long (ms).
pub const RING_MS: u64 = 2_000;
/// Claim lines a second and a scope (a boss fight, else a load); the answer lines have the same budget of their own.
pub const CLAIM_LINES_PER_SECOND: u32 = 4;
pub const CLAIM_LINES_MAX: u32 = 300;
/// The parrier waits this long for the owner's answer (ms).
pub const ANSWER_WAIT_MS: u64 = 3_000;
/// The parrier's copy's animation changes logged around a claim: this long before and after it (ms).
pub const COPY_AROUND_MS: u64 = 500;
/// A throw start (0x12) this long after a claim is logged as its riposte (ms).
pub const RIPOSTE_MS: u64 = 3_000;
/// After a 0x12 read the owner waits this long for its enemy's next animation and the parrier's riposte word (ms).
pub const RIPOSTE_WAIT_MS: u64 = 1_000;
/// The record's enemies at most (the nearest), their reach from any player (m), and how often the list is renewed (ms).
pub const RECORD_MAX: usize = 16;
pub const RECORD_REACH_M: f32 = 20.0;
pub const CANDIDATES_EVERY_MS: u64 = 500;
/// The lead matches a record entry within this much of the claim's time into the animation (ms): one frame at 30 fps
/// (the record has one entry a frame).
pub const LEAD_MATCH_MS: u32 = 34;
/// A stagger starts at most this long after the parry or the apply that caused it (ms): the parried reaction plays at the
/// next behaviour update.
pub const STAGGER_START_MS: u64 = 300;
/// A record entry's throw state (the throw node's state, raw): the thrown side (in a throw, or its death throw).
pub const THROW_TARGET_STATES: [u8; 2] = [4, 6];
/// Any throw state, as thrower or thrown (in a throw, or a death throw).
pub const THROW_STATES: [u8; 4] = [3, 4, 5, 6];

/// One parry claim: the parrier's boot id (random at the game's start), its claim seq, the enemy's handle, the
/// shared-clock time T of the parry, and the parried copy's animation and time into it (spec 05's fast claim values; the
/// side-channel claim word carries the same).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FastClaim {
    pub boot: u32,
    pub seq: u32,
    pub handle: u64,
    pub at_ms: u64,
    pub anim: i32,
    pub into_ms: u32,
    /// docs/plans/2026-12-09b/05 (B): the parried copy's pending reaction on the parrier's game, read at its parry block's
    /// slot-7 entry (after slot 9's request); `None` in a `claim1` word.
    pub reaction: Option<i32>,
}

/// The owner's state reads for one enemy at the apply point (spec 05's research 6); for a side-channel word, read when
/// it is handled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EnemyState {
    pub in_session: bool,
    pub in_apply_task: bool,
    pub loading: bool,
    pub resolves: bool,
    pub not_player: bool,
    pub runs_here: bool,
    pub alive: bool,
    pub dying: bool,
    pub scripted: bool,
    pub in_throw: bool,
    pub latched: bool,
    pub reaction_pending: bool,
    pub parried_anim: bool,
    pub parrier_here: bool,
    pub parrier_usable: bool,
    pub has_parried_reaction: bool,
}

impl EnemyState {
    /// A state every check passes (a read not made is set to this value and named as unread).
    pub const fn passing() -> Self {
        Self {
            in_session: true,
            in_apply_task: true,
            loading: false,
            resolves: true,
            not_player: true,
            runs_here: true,
            alive: true,
            dying: false,
            scripted: false,
            in_throw: false,
            latched: false,
            reaction_pending: false,
            parried_anim: false,
            parrier_here: true,
            parrier_usable: true,
            has_parried_reaction: true,
        }
    }
}

/// Why the owner refuses a claim (spec 05's table, in its order); none is about timing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Refuse {
    NotInSession,
    Unreadable,
    NotInApplyTask,
    Loading,
    Gone,
    NotRunHere,
    Dead,
    Scripted,
    InThrow,
    AlreadyStaggered,
    ParrierNotHere,
    ParrierCopyNotHostile,
    NoParriedReaction,
    /// Plan 2026-12-08/05 (appended: build 24 never receives these codes, its peers never offer `PARRY_SOLE`): a parry
    /// mark on the enemy at or after the start of the parry window the claim names.
    AlreadyParried,
    /// Plan 2026-12-08/05: the apply point did not run within [`APPLY_STALE_MS`] of the queue (a load, a stall).
    ApplyLate,
    /// Plan 2026-12-08/05: the apply point's own checks failed (the enemy's damage module is not the enemy class whose
    /// slot 7 is the hit function, or the claimer's copy is not found by its handle).
    ApplyUnsafe,
}

impl Refuse {
    /// Every reason, in the table's order (its index is its code in the answer word).
    pub const ALL: [Refuse; 16] = [
        Refuse::NotInSession,
        Refuse::Unreadable,
        Refuse::NotInApplyTask,
        Refuse::Loading,
        Refuse::Gone,
        Refuse::NotRunHere,
        Refuse::Dead,
        Refuse::Scripted,
        Refuse::InThrow,
        Refuse::AlreadyStaggered,
        Refuse::ParrierNotHere,
        Refuse::ParrierCopyNotHostile,
        Refuse::NoParriedReaction,
        Refuse::AlreadyParried,
        Refuse::ApplyLate,
        Refuse::ApplyUnsafe,
    ];

    /// The reason's log words.
    pub fn words(self) -> &'static str {
        match self {
            Refuse::NotInSession => "not in session",
            Refuse::Unreadable => "unreadable",
            Refuse::NotInApplyTask => "not in the apply task",
            Refuse::Loading => "loading",
            Refuse::Gone => "gone",
            Refuse::NotRunHere => "not run here",
            Refuse::Dead => "dead",
            Refuse::Scripted => "scripted",
            Refuse::InThrow => "in a throw",
            Refuse::AlreadyStaggered => "already staggered",
            Refuse::ParrierNotHere => "parrier not here",
            Refuse::ParrierCopyNotHostile => "parrier copy not hostile",
            Refuse::NoParriedReaction => "no parried reaction",
            Refuse::AlreadyParried => "already parried",
            Refuse::ApplyLate => "not applied in time",
            Refuse::ApplyUnsafe => "apply point check failed",
        }
    }

    pub fn code(self) -> u8 {
        Refuse::ALL.iter().position(|r| *r == self).unwrap_or(0) as u8
    }

    pub fn from_code(code: u8) -> Option<Self> {
        Refuse::ALL.get(usize::from(code)).copied()
    }
}

/// The state checks, in the table's order (pure); no time enters it. `Unreadable` is the decoder's (a claim that does
/// not decode never gets here).
pub fn state_check(s: &EnemyState) -> Result<(), Refuse> {
    if !s.in_session {
        return Err(Refuse::NotInSession);
    }
    if !s.in_apply_task {
        return Err(Refuse::NotInApplyTask);
    }
    if s.loading {
        return Err(Refuse::Loading);
    }
    if !s.resolves || !s.not_player {
        return Err(Refuse::Gone);
    }
    if !s.runs_here {
        return Err(Refuse::NotRunHere);
    }
    if !s.alive || s.dying {
        return Err(Refuse::Dead);
    }
    if s.scripted {
        return Err(Refuse::Scripted);
    }
    if s.in_throw {
        return Err(Refuse::InThrow);
    }
    if s.latched || s.reaction_pending || s.parried_anim {
        return Err(Refuse::AlreadyStaggered);
    }
    if !s.parrier_here {
        return Err(Refuse::ParrierNotHere);
    }
    if !s.parrier_usable {
        return Err(Refuse::ParrierCopyNotHostile);
    }
    if !s.has_parried_reaction {
        return Err(Refuse::NoParriedReaction);
    }
    Ok(())
}

/// The side-channel claim word's text (the `who` of progress kind 49; its id is the seq): a version tag and the fast
/// claim's values. No player is named in it.
pub fn claim_text(c: &FastClaim) -> String {
    match c.reaction {
        // docs/plans/2026-12-09b/05 (B): `claim2` adds the parried copy's pending reaction; it is sent only when every other
        // game offers [`caps::PARRY_REACTION`] (build 26's parser refuses the extra field).
        Some(r) => format!("claim2 {} {} {:x} {} {} {} {r}", c.boot, c.seq, c.handle, c.at_ms, c.anim, c.into_ms),
        None => format!("claim1 {} {} {:x} {} {} {}", c.boot, c.seq, c.handle, c.at_ms, c.anim, c.into_ms),
    }
}

/// A claim word's values, or `None` for anything else (another tag, a missing or extra field, a number that does not
/// parse). `claim1` has no reaction; `claim2` (docs/plans/2026-12-09b/05) has one more field, the reaction.
pub fn parse_claim(who: &str) -> Option<FastClaim> {
    let mut p = who.split_whitespace();
    let with_reaction = match p.next()? {
        "claim1" => false,
        "claim2" => true,
        _ => return None,
    };
    let mut claim = FastClaim {
        boot: p.next()?.parse().ok()?,
        seq: p.next()?.parse().ok()?,
        handle: u64::from_str_radix(p.next()?, 16).ok()?,
        at_ms: p.next()?.parse().ok()?,
        anim: p.next()?.parse().ok()?,
        into_ms: p.next()?.parse().ok()?,
        reaction: None,
    };
    if with_reaction {
        claim.reaction = Some(p.next()?.parse().ok()?);
    }
    p.next().is_none().then_some(claim)
}

/// The parried reaction ids the enemy damage module's slot +0x50 (`0x14044C310`) gives: 5, or 0x3F3 / 0x3F4 / 0x3F5 when
/// the parried's action-flag byte +0x1D0 is 6 / 7 / 8 (static, 2.7.2.0; PORT items 141 and 174).
pub const PARRIED_REACTIONS: [i32; 4] = [5, 0x3F3, 0x3F4, 0x3F5];

/// No pending reaction (the action-flag module's constructor value and the per-frame consume's reset).
pub const NO_REACTION: i32 = 99_999;

/// What the owner's apply does with a claim's reaction (docs/plans/2026-12-09b/05, design B).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReactionPick {
    /// The owner's own request stands (the switch off, no reaction in the claim, the same id, or an id outside
    /// [`PARRIED_REACTIONS`]).
    Own,
    /// The parried copy's reaction replaces the owner's pending one.
    Claimed(i32),
}

/// The owner's pick after its slot-7 request (pure): the claimed reaction only with the switch on, both ids parried ones
/// (so the owner's own game asked for a parried reaction too and only its variant changes) and the two different.
pub fn reaction_pick(switch_on: bool, own: i32, claimed: Option<i32>) -> ReactionPick {
    match claimed {
        Some(c) if switch_on && c != own && PARRIED_REACTIONS.contains(&c) && PARRIED_REACTIONS.contains(&own) => ReactionPick::Claimed(c),
        _ => ReactionPick::Own,
    }
}

/// One step of the owner's apply of a parry claim, in order (docs/plans/2026-12-09b/05).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplyStep {
    /// The damage struct's constructor, kind 0x40.
    Build,
    /// +0x25E / +0x25F = 0x0101.
    ParryBytes,
    /// The enemy's slot 7 (the game's own reaction request: `0x140445FA0` through the apply's tail).
    Slot7,
    /// The parried copy's reaction written over the pending one when [`reaction_pick`] picks it.
    ClaimedReaction,
    /// The parried latch (action-flag +0x214 |= 0x10).
    Latch,
}

/// The apply's steps (pure). The spec's design A (a second request before the bytes) is not built: research R1 found
/// both vanilla requests compute the same id from the same slot and the second overwrites the first before any consume
/// (PORT item 174), so build 26's list stands and switch 228 adds the claimed reaction after slot 7.
pub fn apply_steps(switch_on: bool, claimed: Option<i32>) -> Vec<ApplyStep> {
    let mut steps = vec![ApplyStep::Build, ApplyStep::ParryBytes, ApplyStep::Slot7];
    if switch_on && claimed.is_some_and(|c| PARRIED_REACTIONS.contains(&c)) {
        steps.push(ApplyStep::ClaimedReaction);
    }
    steps.push(ApplyStep::Latch);
    steps
}

/// How long a parry's reaction trace waits for the enemy's next animation (ms).
pub const TRACE_WAIT_MS: u64 = 3_000;
/// Traces open at once (more are not traced).
pub const TRACES_MAX: usize = 8;
/// Enemies whose parries are counted in one scope.
pub const PARRY_COUNTS_MAX: usize = 32;

/// One vanilla parry's reaction trace (docs/plans/2026-12-09b/05): the parried's pending reaction at its slot-7 entry
/// (after slot 9's request), the one read at the first tick after it (after slot 7's request, unless the per-frame
/// consume ran first), its parry-state byte (+0x1D0), and the next animation it plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParryTrace {
    pub handle: u64,
    pub at_ms: u64,
    pub after_slot9: i32,
    pub state: u8,
    pub anim: i32,
    /// The pending reaction at the first tick and how long after the parry (ms).
    pub after_slot7: Option<(i32, u64)>,
    /// The next animation and when it started after the parry (ms).
    pub next: Option<(i32, u64)>,
    /// This parry's number on this enemy in the scope (a fight, or a load outside one).
    pub count: u32,
}

impl ParryTrace {
    /// One tick (pure): `pending` the parried's pending reaction now and `anim` its animation now (`None` = not found).
    /// Returns true when the trace is done (the next animation seen, the enemy gone or [`TRACE_WAIT_MS`] passed).
    pub fn step(&mut self, now: u64, pending: Option<i32>, anim: Option<i32>) -> bool {
        let age = now.saturating_sub(self.at_ms);
        if let (None, Some(p)) = (self.after_slot7, pending) {
            self.after_slot7 = Some((p, age));
        }
        match anim {
            None => true,
            Some(a) if a != self.anim && self.next.is_none() => {
                self.next = Some((a, age));
                true
            }
            Some(_) => age >= TRACE_WAIT_MS,
        }
    }

    /// The trace's line (pure).
    pub fn text(&self) -> String {
        let slot7 = match self.after_slot7 {
            Some((r, ms)) if r == NO_REACTION => format!("none left ({ms} ms later: consumed)"),
            Some((r, ms)) => format!("{r} (read {ms} ms later)"),
            None => "not read".to_string(),
        };
        let next = match self.next {
            Some((a, ms)) => format!("{a} in {ms} ms"),
            None => format!("none in {TRACE_WAIT_MS} ms (still {})", self.anim),
        };
        format!(
            "combat: parry reaction trace enemy {:#x}: pending after slot9 {}, after slot7 {slot7}, parry state {}, next anim {next}, parry #{} on this enemy this fight",
            self.handle, self.after_slot9, self.state, self.count
        )
    }
}

/// Parries per enemy in one scope (pure, bounded): the number of this one.
pub fn count_parry(counts: &mut Vec<(u64, u32)>, handle: u64) -> u32 {
    if let Some(c) = counts.iter_mut().find(|c| c.0 == handle) {
        c.1 += 1;
        return c.1;
    }
    if counts.len() >= PARRY_COUNTS_MAX {
        counts.remove(0);
    }
    counts.push((handle, 1));
    1
}

/// The owner's outcome for one claim: spec 05's (applied, already staggered, refused) for a fast claim, or what its
/// state checks would have done for a side-channel word (nothing is ever applied from a word).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Applied,
    AlreadyStaggered,
    Refused(Refuse),
    WouldApply,
    WouldRefuse(Refuse),
}

impl Outcome {
    pub fn words(self) -> String {
        match self {
            Outcome::Applied => "applied".to_string(),
            Outcome::AlreadyStaggered => "already staggered".to_string(),
            Outcome::Refused(r) => format!("refused ({})", r.words()),
            Outcome::WouldApply => "would apply".to_string(),
            Outcome::WouldRefuse(r) => format!("would refuse ({})", r.words()),
        }
    }

    /// The outcome's code in the answer word.
    pub fn code(self) -> u8 {
        match self {
            Outcome::Applied => 1,
            Outcome::AlreadyStaggered => 2,
            Outcome::WouldApply => 3,
            Outcome::Refused(r) => 32 + r.code(),
            Outcome::WouldRefuse(r) => 64 + r.code(),
        }
    }

    pub fn from_code(code: u8) -> Option<Self> {
        match code {
            1 => Some(Outcome::Applied),
            2 => Some(Outcome::AlreadyStaggered),
            3 => Some(Outcome::WouldApply),
            32..=63 => Refuse::from_code(code - 32).map(Outcome::Refused),
            64..=95 => Refuse::from_code(code - 64).map(Outcome::WouldRefuse),
            _ => None,
        }
    }

    /// What a state check would have done (pure): a pass is `WouldApply`, a refusal `WouldRefuse`; never `Applied`.
    pub fn would(check: Result<(), Refuse>) -> Self {
        match check {
            Ok(()) => Outcome::WouldApply,
            Err(r) => Outcome::WouldRefuse(r),
        }
    }
}

/// A side-channel claim word's outcome (pure): the same state check as a fast claim, only as a would.
pub fn word_outcome(s: &EnemyState) -> Outcome {
    Outcome::would(state_check(s))
}

/// The owner's answer to one claim: its outcome and the lead it logged (for the parrier's log only).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Answer {
    pub boot: u32,
    pub seq: u32,
    pub outcome: Outcome,
    pub lead_ms: Option<i64>,
}

/// The answer word's text (progress kind 50; its id is the seq): the claim's boot and seq, the outcome's code and the
/// lead (`-` when unknown).
pub fn answer_text(a: &Answer) -> String {
    let lead = a.lead_ms.map_or_else(|| "-".to_string(), |l| l.to_string());
    format!("answer1 {} {} {} {lead}", a.boot, a.seq, a.outcome.code())
}

/// An answer word's values, or `None` for anything else.
pub fn parse_answer(who: &str) -> Option<Answer> {
    let mut p = who.split_whitespace();
    if p.next()? != "answer1" {
        return None;
    }
    let boot = p.next()?.parse().ok()?;
    let seq = p.next()?.parse().ok()?;
    let outcome = Outcome::from_code(p.next()?.parse().ok()?)?;
    let lead = p.next()?;
    let lead_ms = if lead == "-" { None } else { Some(lead.parse().ok()?) };
    p.next().is_none().then_some(Answer { boot, seq, outcome, lead_ms })
}

/// The parrier's riposte after a claim (progress kind 49, its own tag): how far into its copy's stagger the riposte was
/// pressed (its 0x12 sent) and whether the owner's stagger start had restarted that stagger before the press, so the
/// owner can log the 0x12's lead against its own stagger's age.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RiposteNote {
    pub boot: u32,
    pub seq: u32,
    pub copy_stagger_ms: Option<u64>,
    pub restarted: bool,
}

pub fn riposte_text(r: &RiposteNote) -> String {
    let age = r.copy_stagger_ms.map_or_else(|| "-".to_string(), |a| a.to_string());
    format!("riposte1 {} {} {age} {}", r.boot, r.seq, u8::from(r.restarted))
}

pub fn parse_riposte(who: &str) -> Option<RiposteNote> {
    let mut p = who.split_whitespace();
    if p.next()? != "riposte1" {
        return None;
    }
    let boot = p.next()?.parse().ok()?;
    let seq = p.next()?.parse().ok()?;
    let age = p.next()?;
    let copy_stagger_ms = if age == "-" { None } else { Some(age.parse().ok()?) };
    let restarted = match p.next()? {
        "0" => false,
        "1" => true,
        _ => return None,
    };
    p.next().is_none().then_some(RiposteNote { boot, seq, copy_stagger_ms, restarted })
}

/// Whether a parry is a claim (pure): this game's main player parried a character that is present, is not a player, and
/// that this game does not run for sure (an unknown owner is never claimed). Spirit ashes and summons never claim.
pub fn claimable(parrier_main: bool, parried_present: bool, parried_player: bool, parried_runs_here: Option<bool>) -> bool {
    parrier_main && parried_present && !parried_player && parried_runs_here == Some(false)
}

/// How a claim goes to the enemy's owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Carrier {
    /// Spec 05's fast claim (this spec logs it and sends no word).
    Fast,
    /// The side-channel claim word (log only).
    Word,
    /// No peer takes claims: logged here only.
    Nobody,
}

impl Carrier {
    pub fn words(self) -> &'static str {
        match self {
            Carrier::Fast => "fast claim",
            Carrier::Word => "side-channel word",
            Carrier::Nobody => "nothing sent",
        }
    }
}

/// The carrier and the peer of a claim (pure): spec 05's fast claim when a peer applies claims, else the word to a peer
/// that offers claim logging, else nothing.
pub fn carrier(fast_peer: Option<u64>, word_peer: Option<u64>) -> (Carrier, Option<u64>) {
    match (fast_peer, word_peer) {
        (Some(p), _) => (Carrier::Fast, Some(p)),
        (None, Some(p)) => (Carrier::Word, Some(p)),
        (None, None) => (Carrier::Nobody, None),
    }
}

/// Who an enemy's hit landed on (on this game).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Victim {
    /// This game's own player.
    OwnPlayer,
    /// Another player's copy.
    Player,
    /// Any other character (a spirit ash, an NPC summon).
    Other,
}

/// Hits counted by victim.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HitCounts {
    pub own: u32,
    pub player: u32,
    pub other: u32,
}

impl HitCounts {
    pub fn total(&self) -> u32 {
        self.own + self.player + self.other
    }

    /// `{n} ({victims})`: "0 (none)", "2 (own player 1, spirit or summon 1)".
    pub fn words(&self) -> String {
        let parts: Vec<String> = [(self.own, "own player"), (self.player, "a player's copy"), (self.other, "spirit or summon")]
            .iter()
            .filter(|(n, _)| *n > 0)
            .map(|(n, w)| format!("{w} {n}"))
            .collect();
        if parts.is_empty() { "0 (none)".to_string() } else { format!("{} ({})", self.total(), parts.join(", ")) }
    }
}

/// One frame of one enemy in the record: the shared-clock time, its animation and time into it, `parryable`, the parried
/// latch and its throw node's state (raw; 0 when not read).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    pub at_ms: u64,
    pub anim: i32,
    pub into_ms: u32,
    pub parryable: bool,
    pub latched: bool,
    pub throw: u8,
}

/// One enemy's last [`RING_MS`] (one entry a frame), and the hits it landed (time, victim). For the lead, the counts and
/// the lines only: no outcome depends on it.
#[derive(Debug, Clone, Default)]
pub struct Ring {
    entries: VecDeque<Entry>,
    hits: VecDeque<(u64, Victim)>,
}

/// Hits kept per enemy at most.
const RING_HITS_MAX: usize = 64;
/// Entries kept per enemy at most (2 s at 120 fps): a shared clock that jumps back cannot grow a ring.
const RING_ENTRIES_MAX: usize = 256;

impl Ring {
    pub fn push(&mut self, e: Entry) {
        if self.entries.len() >= RING_ENTRIES_MAX {
            self.entries.pop_front();
        }
        self.entries.push_back(e);
        self.forget(e.at_ms);
    }

    pub fn hit(&mut self, at_ms: u64, victim: Victim) {
        if self.hits.len() >= RING_HITS_MAX {
            self.hits.pop_front();
        }
        self.hits.push_back((at_ms, victim));
        self.forget(at_ms);
    }

    /// Everything older than [`RING_MS`] before `now_ms` goes.
    pub fn forget(&mut self, now_ms: u64) {
        let keep_from = now_ms.saturating_sub(RING_MS);
        while self.entries.front().is_some_and(|e| e.at_ms < keep_from) {
            self.entries.pop_front();
        }
        while self.hits.front().is_some_and(|h| h.0 < keep_from) {
            self.hits.pop_front();
        }
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty() && self.hits.is_empty()
    }

    pub fn newest(&self) -> Option<Entry> {
        self.entries.back().copied()
    }

    /// The lead (pure): T (`at_ms`, the parry on the parrier's copy) minus the time the real enemy was at the claim's
    /// time into the claim's animation, from the entry nearest to that point (within [`LEAD_MATCH_MS`], so the swing of a
    /// two-swing animation is told apart by the time into it); of several plays of the animation in the record, the one
    /// nearest to T. Positive = the parrier's view was behind. `None` = no entry matches (another animation, or older than
    /// [`RING_MS`]): `lead unknown`.
    pub fn lead(&self, anim: i32, into_ms: u32, at_ms: u64) -> Option<i64> {
        self.entries
            .iter()
            .filter(|e| e.anim == anim && e.into_ms.abs_diff(into_ms) <= LEAD_MATCH_MS)
            .map(|e| {
                let there = e.at_ms as i64 + (i64::from(into_ms) - i64::from(e.into_ms));
                (at_ms as i64 - there, e.into_ms.abs_diff(into_ms))
            })
            .min_by_key(|&(lead, off)| (lead.unsigned_abs(), off))
            .map(|(lead, _)| lead)
    }

    /// Whether the entry the lead matched was `parryable`, and in how many entries of that play of the animation the
    /// record saw `parryable` set (pure; the same match as [`Ring::lead`]): research 1's question (is the flag set for the
    /// whole window or one frame) answered by the logs.
    pub fn parryable_at(&self, anim: i32, into_ms: u32, at_ms: u64) -> Option<(bool, u32)> {
        let e = self.matched(anim, into_ms, at_ms)?;
        let start = e.at_ms.saturating_sub(u64::from(e.into_ms));
        let frames = self
            .entries
            .iter()
            .filter(|f| {
                f.anim == anim && f.parryable && f.at_ms.saturating_sub(u64::from(f.into_ms)).abs_diff(start) <= u64::from(LEAD_MATCH_MS)
            })
            .count() as u32;
        Some((e.parryable, frames))
    }

    /// The entry [`Ring::lead`] and [`Ring::parryable_at`] match for a claim (the same rule).
    fn matched(&self, anim: i32, into_ms: u32, at_ms: u64) -> Option<&Entry> {
        self.entries.iter().filter(|e| e.anim == anim && e.into_ms.abs_diff(into_ms) <= LEAD_MATCH_MS).min_by_key(|e| {
            let there = e.at_ms as i64 + (i64::from(into_ms) - i64::from(e.into_ms));
            ((at_ms as i64 - there).unsigned_abs(), e.into_ms.abs_diff(into_ms))
        })
    }

    /// When the claimed play began on this game (shared ms): the matched entry's time minus its time into it (cross
    /// review of build 24: the owner's hit count starts there, not at the animation its enemy plays when the word
    /// arrives, which is often the next swing of the combo). `None` when no entry matches (the lead is unknown too).
    pub fn play_start(&self, anim: i32, into_ms: u32, at_ms: u64) -> Option<u64> {
        self.matched(anim, into_ms, at_ms).map(|e| e.at_ms.saturating_sub(u64::from(e.into_ms)))
    }

    /// The owner line's hit count for a claim (pure): the hits since the claimed play began ([`Ring::play_start`]), and
    /// `true`; with no matching entry, the hits since the newest entry's animation began ([`Ring::anim_start`]), and
    /// `false` (the line names the fallback).
    pub fn claim_hits(&self, anim: i32, into_ms: u32, at_ms: u64) -> (HitCounts, bool) {
        match self.play_start(anim, into_ms, at_ms) {
            Some(from) => (self.hits_since(from), true),
            None => (self.hits_since(self.anim_start().unwrap_or(0)), false),
        }
    }

    /// When the animation of the newest entry began (shared ms): its time minus its time into it.
    pub fn anim_start(&self) -> Option<u64> {
        self.newest().map(|e| e.at_ms.saturating_sub(u64::from(e.into_ms)))
    }

    /// The hits landed at or after `from_ms`, by victim.
    pub fn hits_since(&self, from_ms: u64) -> HitCounts {
        let mut c = HitCounts::default();
        for &(_, v) in self.hits.iter().filter(|(at, _)| *at >= from_ms) {
            match v {
                Victim::OwnPlayer => c.own += 1,
                Victim::Player => c.player += 1,
                Victim::Other => c.other += 1,
            }
        }
        c
    }

    /// The animation starts the record saw (another animation, or the same one begun again) that began between
    /// `from_ms` and `to_ms`: (animation, start ms), oldest first.
    pub fn starts(&self, from_ms: u64, to_ms: u64) -> Vec<(i32, u64)> {
        let mut out = Vec::new();
        let mut prev: Option<&Entry> = None;
        for e in &self.entries {
            if let Some(p) = prev
                && (e.anim != p.anim || e.into_ms < p.into_ms)
            {
                let start = e.at_ms.saturating_sub(u64::from(e.into_ms));
                if (from_ms..=to_ms).contains(&start) {
                    out.push((e.anim, start));
                }
            }
            prev = Some(e);
        }
        out
    }

    /// The animations in the record, newest first, at most `max` (for a `lead unknown` line: the ids the real enemy
    /// played, so the first session answers research 2 live).
    pub fn anims(&self, max: usize) -> Vec<i32> {
        let mut out: Vec<i32> = Vec::new();
        for e in self.entries.iter().rev() {
            if !out.contains(&e.anim) {
                out.push(e.anim);
                if out.len() >= max {
                    break;
                }
            }
        }
        out
    }

    /// Whether an entry between `from_ms` and `to_ms` shows the enemy thrown ([`THROW_TARGET_STATES`]).
    pub fn thrown_between(&self, from_ms: u64, to_ms: u64) -> bool {
        self.entries.iter().any(|e| (from_ms..=to_ms).contains(&e.at_ms) && THROW_TARGET_STATES.contains(&e.throw))
    }
}

/// The own parry nearest to T among `own` (shared ms), if any within [`RING_MS`] of T (pure): an older parry of the same
/// enemy is another swing, not this one.
pub fn nearest_own_parry(own: &[u64], t_ms: u64) -> Option<u64> {
    own.iter().copied().filter(|at| at.abs_diff(t_ms) <= RING_MS).min_by_key(|&at| at.abs_diff(t_ms))
}

/// Own parries kept per enemy at most, and enemies with any (each kept [`RING_MS`]).
const OWN_PARRIES_MAX: usize = 8;
const OWN_PARRY_ENEMIES_MAX: usize = 32;

/// This game's own parries of the enemies it runs (shared ms), kept [`RING_MS`] per enemy (pure): the owner line's `own
/// parry`. An enemy whose parries all aged out is dropped, so the enemy cap only counts enemies parried lately.
#[derive(Debug, Clone, Default)]
pub struct OwnParries {
    by_enemy: HashMap<u64, VecDeque<u64>>,
}

impl OwnParries {
    /// An own parry of `handle` at `at_ms` (older ones forgotten first; past the enemy cap it is not kept).
    pub fn add(&mut self, handle: u64, at_ms: u64) {
        self.forget(at_ms);
        if self.by_enemy.len() >= OWN_PARRY_ENEMIES_MAX && !self.by_enemy.contains_key(&handle) {
            return;
        }
        let own = self.by_enemy.entry(handle).or_default();
        if own.len() >= OWN_PARRIES_MAX {
            own.pop_front();
        }
        own.push_back(at_ms);
    }

    /// Everything not within [`RING_MS`] of `now_ms` goes (either side: a shared clock that jumped back leaves nothing
    /// stranded in its future), and enemies left with none.
    pub fn forget(&mut self, now_ms: u64) {
        for own in self.by_enemy.values_mut() {
            own.retain(|at| at.abs_diff(now_ms) <= RING_MS);
        }
        self.by_enemy.retain(|_, own| !own.is_empty());
    }

    /// The own parry of `handle` nearest to T, within [`RING_MS`] of it ([`nearest_own_parry`]).
    pub fn nearest(&self, handle: u64, t_ms: u64) -> Option<u64> {
        let own: Vec<u64> = self.by_enemy.get(&handle).map(|o| o.iter().copied().collect()).unwrap_or_default();
        nearest_own_parry(&own, t_ms)
    }

    pub fn clear(&mut self) {
        self.by_enemy.clear();
    }

    /// Enemies with an own parry kept.
    pub fn enemies(&self) -> usize {
        self.by_enemy.len()
    }
}

/// The owner's record misses, per scope (a boss fight, else a load; spec 04's failure path "lead unknown, counted"): the
/// claims received, how many got a lead, how many did not with the enemy in the record (research 2's disproof), how many
/// named an enemy the record did not hold, and the most enemies near that the 16-enemy cap left out of one walk.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RecordCounts {
    pub claims: u32,
    pub lead_known: u32,
    pub unknown_in_record: u32,
    pub not_in_record: u32,
    pub most_past_cap: u32,
    /// Spec 2026-12-09/04: force parries this game left to a partner, and how many of them its claim followed.
    pub force_left: u32,
    pub force_claimed: u32,
}

impl RecordCounts {
    /// One claim received: whether its enemy had entries in the record, and whether a lead was found.
    pub fn claim(&mut self, in_record: bool, lead_known: bool) {
        self.claims = self.claims.saturating_add(1);
        match (in_record, lead_known) {
            (_, true) => self.lead_known = self.lead_known.saturating_add(1),
            (true, false) => self.unknown_in_record = self.unknown_in_record.saturating_add(1),
            (false, false) => self.not_in_record = self.not_in_record.saturating_add(1),
        }
    }

    /// One walk of the character sets: `past_cap` enemies near were left out by [`RECORD_MAX`].
    pub fn walk(&mut self, past_cap: u32) {
        self.most_past_cap = self.most_past_cap.max(past_cap);
    }

    /// Force parries left to a partner (spec 2026-12-09/04), and how many of them a claim followed.
    pub fn force(&mut self, left: u32, claimed: u32) {
        self.force_left = self.force_left.saturating_add(left);
        self.force_claimed = self.force_claimed.saturating_add(claimed);
    }

    /// The scope's summary line (`scope` = "fight" or "load"), or `None` when no claim was received and no force parry
    /// was left in it.
    pub fn summary(&self, scope: &str) -> Option<String> {
        (self.claims > 0 || self.force_left > 0).then(|| {
            format!(
                "combat: claim record this {scope}: {} claims received; lead known {}, lead unknown with the enemy in the record {}, not in the record {}; most enemies near past the {RECORD_MAX} in one walk {}{}",
                self.claims,
                self.lead_known,
                self.unknown_in_record,
                self.not_in_record,
                self.most_past_cap,
                if self.force_left > 0 {
                    format!("; force parries left to a partner {} (a claim followed {})", self.force_left, self.force_claimed)
                } else {
                    String::new()
                }
            )
        })
    }
}

/// `none` or `at {t2} ms ({d} ms before|after T)` (pure).
pub fn own_parry_words(own: Option<u64>, t_ms: u64) -> String {
    match own {
        None => "none".to_string(),
        Some(at) if at <= t_ms => format!("at {at} ms ({} ms before T)", t_ms - at),
        Some(at) => format!("at {at} ms ({} ms after T)", at - t_ms),
    }
}

/// A fight boss's AI target as the fix batch's `boss_watch` last read it (once a second), for the owner's claim line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BossSeen {
    ThisPlayer,
    /// A peer's copy: that peer's Steam ID (logged as its tag only).
    PeerCopy(u64),
    NoTarget,
    Other,
    Unknown,
    /// A field enemy, `boss_target_watch` off, or no read stored.
    NotRead,
}

/// The boss target's words (pure), with the age of the read when there is one.
pub fn boss_target_words(seen: BossSeen, age_ms: Option<u64>) -> String {
    let what = match seen {
        BossSeen::ThisPlayer => "this player".to_string(),
        BossSeen::PeerCopy(peer) => format!("peer copy {}", crate::diagnostics::peer_tag(peer)),
        BossSeen::NoTarget => "none".to_string(),
        BossSeen::Other => "other".to_string(),
        BossSeen::Unknown => "unknown".to_string(),
        BossSeen::NotRead => return "not read".to_string(),
    };
    match age_ms {
        Some(age) => format!("{what} (read {age} ms before)"),
        None => what,
    }
}

/// The owner's line for one claim (pure): everything in it is logged, and only `outcome` came from a decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnerLine {
    pub seq: u32,
    pub from: String,
    pub carrier: Carrier,
    pub handle: u64,
    pub outcome: Outcome,
    /// The state reads not made (set passing): named after the outcome.
    pub unread: Vec<&'static str>,
    pub lead_ms: Option<i64>,
    /// When the lead is unknown: the animations the record holds for that enemy (none = not in the record).
    pub record_anims: Option<Vec<i32>>,
    /// The matched entry's `parryable` and the entries of that play with it set ([`Ring::parryable_at`]).
    pub parryable: Option<(bool, u32)>,
    pub arrival: Option<(i32, u32)>,
    pub own_parry: String,
    pub hits: HitCounts,
    /// `hits` counted from the claimed play's start ([`Ring::claim_hits`]); `false`: from the start of the animation its
    /// enemy played at arrival (the claimed play not in the record).
    pub hits_from_play: bool,
    pub boss: String,
}

impl OwnerLine {
    pub fn text(&self) -> String {
        let unread = if self.unread.is_empty() { String::new() } else { format!(" (unread: {})", self.unread.join(", ")) };
        let lead = match (self.lead_ms, &self.record_anims) {
            (Some(l), _) => {
                let p = match self.parryable {
                    Some((true, n)) => format!(", parryable there ({n} frames of that play)"),
                    Some((false, n)) => format!(", not parryable there ({n} frames of that play)"),
                    None => String::new(),
                };
                format!("lead {l} ms{p}")
            }
            (None, None) => "lead unknown (not in the record)".to_string(),
            (None, Some(ids)) if ids.is_empty() => "lead unknown (no entry)".to_string(),
            (None, Some(ids)) => {
                let ids: Vec<String> = ids.iter().map(|i| i.to_string()).collect();
                format!("lead unknown (record anims {})", ids.join(" "))
            }
        };
        let arrival = match self.arrival {
            Some((id, e)) => format!("anim at arrival {id} ({e} ms in)"),
            None => "anim at arrival unknown".to_string(),
        };
        let hits = if self.hits_from_play {
            format!("hits since the claimed play began {}", self.hits.words())
        } else {
            format!("hits since its anim at arrival began {} (claimed play not in the record)", self.hits.words())
        };
        format!(
            "combat: claim {} from {} ({}) for enemy {:#x} - {}{unread}; {lead}; {arrival}; own parry {}; {hits}; boss target {}",
            self.seq,
            self.from,
            if self.carrier == Carrier::Fast { "fast" } else { "word" },
            self.handle,
            self.outcome.words(),
            self.own_parry,
            self.boss
        )
    }
}

/// The stagger that a parry or an apply at `from_ms` started, as the record saw it at `at_ms` (pure): the first
/// animation start within [`STAGGER_START_MS`] after `from_ms` (`starts`, oldest first, from [`Ring::starts`]), and its
/// latest start again before `at_ms`: (its age at `at_ms`, whether it was started again). `None` when no animation
/// started after it.
pub fn stagger_age(starts: &[(i32, u64)], from_ms: u64, at_ms: u64) -> Option<(u64, bool)> {
    let &(anim, first) = starts.iter().find(|(_, s)| *s + 50 >= from_ms && *s <= from_ms + STAGGER_START_MS)?;
    let last = starts.iter().filter(|(a, s)| *a == anim && *s >= first && *s <= at_ms).map(|(_, s)| *s).max()?;
    Some((at_ms.saturating_sub(last), last > first))
}

/// The 0x12's lead against the stagger's age (pure): how far into its stagger the parrier's copy was at the press,
/// minus how far into its stagger the owner's real enemy was when the 0x12 was read. Positive = the riposte arrived
/// early for the owner's stagger.
pub fn stagger_lead(copy_age_ms: u64, real_age_ms: u64) -> i64 {
    copy_age_ms as i64 - real_age_ms as i64
}

// ---- One parry verdict (docs/plans/2026-12-08/05-one-parry-verdict.md, PORT item 147) ----------------------------
//
// The parrier's game is the only judge of its player's parries: the enemy's owner suppresses its own copy-parries of a
// partner that offers `caps::PARRY_SOLE` (its slot-9 hook, [`suppress`]) and applies that partner's claim words itself
// at its apply point, after the refusals of decision 4 ([`sole_check`]: the state checks, [`already_parried`] by the
// bit-10 window, [`scripted`] by play). An automatic [`Breaker`] withdraws `PARRY_SOLE` for the session.

/// A received claim's (peer, boot, seq) is remembered this long (ms): a side-channel resend is never applied twice.
pub const SOLE_SEEN_MS: u64 = 10_000;
/// Claims remembered at most (older ones go first).
const SOLE_SEEN_MAX: usize = 256;
/// The parry window's start when the record holds no rising edge of bit 10 at or before T: T minus this (ms).
pub const WINDOW_FALLBACK_MS: u64 = 300;
/// A queued apply the apply point has not run within this long is refused [`Refuse::ApplyLate`] (ms).
pub const APPLY_STALE_MS: u64 = 500;
/// After an apply, the enemy has this many frames to start its parried reaction (a new play) before it counts as a
/// miss for the [`Breaker`].
pub const STAGGER_FRAMES: u32 = 10;
/// Misses in a row that trip the [`Breaker`].
pub const BREAKER_MISSES: u8 = 2;
/// A play that starts within this long after a hit on that enemy, on each of its first [`OVERLAY_STARTS`] starts, is a
/// hit-flinch overlay (ms; R3's fallback: the time-act module charts no layer).
pub const OVERLAY_AFTER_HIT_MS: u64 = 80;
pub const OVERLAY_STARTS: u8 = 3;
/// Overlay candidates kept at most (by enemy type and animation).
const OVERLAY_KEYS_MAX: usize = 512;
/// The 8 ms combat poll of the side-channel driver while a sole pair is in a fight or near a candidate enemy (ms).
pub const FAST_POLL_MS: u64 = 8;

/// The received claims by (peer, boot, seq), each kept [`SOLE_SEEN_MS`] (pure).
#[derive(Debug, Clone, Default)]
pub struct SeenClaims {
    seen: VecDeque<((u64, u32, u32), u64)>,
}

impl SeenClaims {
    /// Whether this claim is new (and remember it); a repeat within [`SOLE_SEEN_MS`] is `false`.
    pub fn first(&mut self, peer: u64, boot: u32, seq: u32, now_ms: u64) -> bool {
        while self.seen.front().is_some_and(|(_, at)| now_ms.saturating_sub(*at) > SOLE_SEEN_MS) {
            self.seen.pop_front();
        }
        let key = (peer, boot, seq);
        if self.seen.iter().any(|(k, _)| *k == key) {
            return false;
        }
        if self.seen.len() >= SOLE_SEEN_MAX {
            self.seen.pop_front();
        }
        self.seen.push_back((key, now_ms));
        true
    }

    pub fn clear(&mut self) {
        self.seen.clear();
    }
}

impl Ring {
    /// The start of the parry window that holds T (pure): the last rising edge of `parryable` (an entry with it set
    /// after one without it, or the record's first entry with it set) at or before `t_ms`. `None` when the record holds
    /// none.
    pub fn parry_window_start(&self, t_ms: u64) -> Option<u64> {
        let mut prev = false;
        let mut start = None;
        for e in self.entries.iter().take_while(|e| e.at_ms <= t_ms) {
            if e.parryable && !prev {
                start = Some(e.at_ms);
            }
            prev = e.parryable;
        }
        start
    }

    /// The newest entry's play that is not an overlay (pure; R3's base layer): the animation the enemy's body plays.
    pub fn newest_play(&self, is_overlay: impl Fn(i32) -> bool) -> Option<i32> {
        self.entries.iter().rev().map(|e| e.anim).find(|&a| !is_overlay(a))
    }
}

/// The window start a claim is judged from (pure): the record's last rising edge of bit 10 at or before T, else T minus
/// [`WINDOW_FALLBACK_MS`].
pub fn window_from(edge: Option<u64>, t_ms: u64) -> u64 {
    edge.unwrap_or_else(|| t_ms.saturating_sub(WINDOW_FALLBACK_MS))
}

/// Decision 4's "already parried" (pure): a parry mark on this enemy (shared ms, any parrier, our applies too) at or
/// after the window's start and not after now. A mark of the previous swing (before this window rose) does not count.
pub fn already_parried(marks: &[u64], window_from_ms: u64, now_ms: u64) -> bool {
    marks.iter().any(|&m| m >= window_from_ms && m <= now_ms)
}

/// Decision 4's "scripted" (pure): a cutscene on this game, or a current base-layer play that is neither the claimed
/// play nor one ever seen with bit 10 on this enemy. No time window enters it; an unknown play is not scripted.
pub fn scripted(cutscene: bool, base_play: Option<i32>, claimed: i32, ever_parryable: impl Fn(i32) -> bool) -> bool {
    cutscene || base_play.is_some_and(|p| p != claimed && !ever_parryable(p))
}

/// Decision 4's throw refusal (pure): the throw node's state as thrower or thrown, or either death throw ([`THROW_STATES`]);
/// never the action-flag bits 2/3 (crit co-op clears bit 3).
pub fn in_throw(throw_state: u8) -> bool {
    THROW_STATES.contains(&throw_state)
}

/// The owner's checks for a sole claim, in decision 4's order (pure): [`state_check`] without its scripted test, then
/// already parried, then scripted.
pub fn sole_check(s: &EnemyState, already: bool, scripted_now: bool) -> Result<(), Refuse> {
    state_check(&EnemyState { scripted: false, ..*s })?;
    if already {
        return Err(Refuse::AlreadyParried);
    }
    if scripted_now {
        return Err(Refuse::Scripted);
    }
    Ok(())
}

/// The hit test's two calls of the parry test (slot 9), by the return address `[rsp]` at the hook's entry
/// (docs/plans/2026-12-09/04-force-parry-one-verdict.md, PORT item 161).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SoleSite {
    /// The parry block (base+0x44B53B).
    Parry,
    /// The defender's force-parry block (base+0x44B2E8).
    ForceParry,
}

/// Which of the hit test's parry-test calls returns to `ret_rva` (pure; `sites` = the parry block's and the force-parry
/// block's return addresses, image-relative, in that order); any other caller is `None` (vanilla).
pub fn sole_return_site(ret_rva: usize, sites: &[usize; 2]) -> Option<SoleSite> {
    if ret_rva == sites[0] {
        Some(SoleSite::Parry)
    } else if ret_rva == sites[1] {
        Some(SoleSite::ForceParry)
    } else {
        None
    }
}

/// What the slot-9 hook knows about one call (decision 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SoleGate {
    /// The call returns to the parry block (`[rsp]` = base+0x44B53B), not the force-parry block.
    pub at_parry_block: bool,
    /// The call returns to the defender's force-parry block (`[rsp]` = base+0x44B2E8; spec 2026-12-09/04).
    pub at_force_parry_block: bool,
    /// Live switch `force_parry_sole` on (spec 2026-12-09/04): the force-parry block is a sole site too.
    pub force_switch_on: bool,
    /// The parrier (rdx) is a player character that is not this game's main player.
    pub parrier_copy: bool,
    /// That copy's peer has a fresh hello offering `PARRY_SOLE` and this game offers it ([`pair`]).
    pub peer_sole: bool,
    /// The parried is a non-player character this game runs.
    pub parried_enemy_here: bool,
    /// Live switch `parry_claims` on.
    pub switch_on: bool,
    /// The breaker tripped this session.
    pub tripped: bool,
}

/// Whether the slot-9 hook returns the vanilla "no parry" without calling the game (pure): only for a fresh sole peer's
/// copy at the parry block (or, with `force_parry_sole` on, the defender's force-parry block: spec 2026-12-09/04, which
/// reverses 2026-12-08/05 decision 5), on an enemy this game runs, with the switch on and the breaker not tripped.
pub fn suppress(g: SoleGate) -> bool {
    let site = g.at_parry_block || (g.at_force_parry_block && g.force_switch_on);
    site && g.parrier_copy && g.peer_sole && g.parried_enemy_here && g.switch_on && !g.tripped
}

/// How long the enemy's owner waits for a partner's claim after leaving a force parry to it, for its line (spec
/// 2026-12-09/04).
pub const FORCE_CLAIM_WAIT_MS: u64 = 1_500;
/// A claim this long before the force parry was left still counts as its claim (the side channel can beat the hit test).
pub const FORCE_CLAIM_EARLY_MS: u64 = 500;

/// What became of a force parry left to a partner (pure, spec 2026-12-09/04): its claim arrived (ms after the left
/// parry, 0 when it came first), none within [`FORCE_CLAIM_WAIT_MS`], or still waiting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForceClaim {
    Waiting,
    Arrived(u64),
    None,
}

/// The outcome of one left force parry at `now` (monotonic ms): the first claim of the same peer for the same enemy at
/// or after `left_at - FORCE_CLAIM_EARLY_MS` within the wait; `claims` are (peer, enemy, arrival).
pub fn force_claim(left_at: u64, peer: u64, enemy: u64, claims: &[(u64, u64, u64)], now: u64) -> ForceClaim {
    let from = left_at.saturating_sub(FORCE_CLAIM_EARLY_MS);
    let until = left_at.saturating_add(FORCE_CLAIM_WAIT_MS);
    let first = claims.iter().filter(|(p, e, at)| *p == peer && *e == enemy && *at >= from && *at <= until).map(|(_, _, at)| *at).min();
    match first {
        Some(at) => ForceClaim::Arrived(at.saturating_sub(left_at)),
        None if now > until => ForceClaim::None,
        None => ForceClaim::Waiting,
    }
}

/// The force line's claim words (pure).
pub fn force_claim_words(c: ForceClaim) -> String {
    match c {
        ForceClaim::Arrived(ms) => format!("claim arrived {ms} ms later"),
        ForceClaim::None => format!("claim none in {FORCE_CLAIM_WAIT_MS} ms"),
        ForceClaim::Waiting => "claim not yet".to_string(),
    }
}

/// Why the breaker tripped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trip {
    /// [`BREAKER_MISSES`] applies in a row with no new play within [`STAGGER_FRAMES`].
    NoReaction,
    /// A parry mark on an enemy still inside a stagger this game applied.
    MarkInStagger,
}

impl Trip {
    pub fn words(self) -> &'static str {
        match self {
            Trip::NoReaction => "two applies in a row with no parried reaction within 10 frames",
            Trip::MarkInStagger => "a parry mark on an enemy inside a stagger this game applied",
        }
    }
}

/// Decision 6's automatic breaker (pure): once tripped, `PARRY_SOLE` leaves the hello for the session. Each method
/// returns the trip once, on the transition (one warn line).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Breaker {
    misses: u8,
    tripped: Option<Trip>,
}

impl Breaker {
    /// One apply's verdict: whether the enemy started a new play within [`STAGGER_FRAMES`]. A reaction resets the count.
    pub fn applied(&mut self, reacted: bool) -> Option<Trip> {
        if self.tripped.is_some() {
            return None;
        }
        if reacted {
            self.misses = 0;
            return None;
        }
        self.misses = self.misses.saturating_add(1);
        (self.misses >= BREAKER_MISSES).then(|| self.trip(Trip::NoReaction)).flatten()
    }

    /// A parry mark on an enemy inside a stagger this game applied.
    pub fn mark_in_stagger(&mut self) -> Option<Trip> {
        self.trip(Trip::MarkInStagger)
    }

    fn trip(&mut self, why: Trip) -> Option<Trip> {
        if self.tripped.is_some() {
            return None;
        }
        self.tripped = Some(why);
        Some(why)
    }

    pub fn tripped(&self) -> Option<Trip> {
        self.tripped
    }
}

/// R3's fallback (pure): hit-flinch overlays learned from data. A play that starts within [`OVERLAY_AFTER_HIT_MS`] after
/// a hit on that enemy on each of its first [`OVERLAY_STARTS`] starts is an overlay, by (enemy type, animation); it is
/// left out of play tracking and of the scripted rule.
#[derive(Debug, Clone, Default)]
pub struct Overlays {
    /// (starts counted, starts after a hit) for keys not yet decided.
    seen: HashMap<(u32, i32), (u8, u8)>,
    learned: HashSet<(u32, i32)>,
}

impl Overlays {
    /// A start of `anim` on an enemy of type `kind` at `start_ms`, with that enemy's last hit (shared ms). `true` the
    /// once the pair is learned as an overlay.
    pub fn start(&mut self, kind: u32, anim: i32, start_ms: u64, last_hit_ms: Option<u64>) -> bool {
        let key = (kind, anim);
        if self.learned.contains(&key) {
            return false;
        }
        if !self.seen.contains_key(&key) && self.seen.len() >= OVERLAY_KEYS_MAX {
            return false;
        }
        let after_hit = last_hit_ms.is_some_and(|hit| start_ms.saturating_add(u64::from(LEAD_MATCH_MS)) >= hit && start_ms <= hit + OVERLAY_AFTER_HIT_MS);
        let counts = self.seen.entry(key).or_insert((0, 0));
        if counts.0 >= OVERLAY_STARTS {
            return false;
        }
        counts.0 += 1;
        counts.1 += u8::from(after_hit);
        if counts.0 == OVERLAY_STARTS && counts.1 == OVERLAY_STARTS {
            self.seen.remove(&key);
            self.learned.insert(key);
            return true;
        }
        false
    }

    pub fn is_overlay(&self, kind: u32, anim: i32) -> bool {
        self.learned.contains(&(kind, anim))
    }
}

/// The claim carrier's delays in one minute of fights (ms): arrival minus T (pure).
#[derive(Debug, Clone, Default)]
pub struct Delays {
    ms: Vec<u64>,
}

impl Delays {
    pub fn add(&mut self, ms: u64) {
        if self.ms.len() < 256 {
            self.ms.push(ms);
        }
    }

    /// (min, median, max, count), or `None` with none; the list starts again.
    pub fn take(&mut self) -> Option<(u64, u64, u64, usize)> {
        if self.ms.is_empty() {
            return None;
        }
        let mut v = std::mem::take(&mut self.ms);
        v.sort_unstable();
        Some((v[0], v[v.len() / 2], v[v.len() - 1], v.len()))
    }
}

/// Review of plan 2026-12-08/05: a sole claim that reaches the owner more than this long after its parry (T, shared
/// clock) is refused [`Refuse::ApplyLate`] (ms). The carrier measured 180-292 ms on the 100 ms poll (60-110 ms expected
/// on the 8 ms one) and the shared clock is good to about 50 ms; a word held through a side-channel stall or a link
/// repair (the reliable carrier queues it) would otherwise stagger a later swing. Well inside [`RING_MS`], so the
/// claim's parry window is still in the owner's record.
pub const CLAIM_MAX_AGE_MS: u64 = 1_000;
const _: () = assert!(CLAIM_MAX_AGE_MS < RING_MS);
/// Review of plan 2026-12-08/05: the copy-parry suppression needs the side channel heard within this long (ms): about
/// three of its 1 s heartbeats. A silent channel cannot carry the claims, so the slot-9 hook passes through at once
/// (the plan's failure path) instead of after the hello's 90 s.
pub const LINK_FRESH_MS: u64 = 3_000;
/// Review of plan 2026-12-08/05: a play that starts within this long after a parry mark on that enemy (any parrier, our
/// applies too) is its parried reaction, never counted as "after a hit" by the overlay learner (ms; 10 frames at 60
/// fps plus margin).
pub const PARRY_START_NEAR_MS: u64 = 250;

/// Whether a sole claim arrived too late to apply (pure): more than [`CLAIM_MAX_AGE_MS`] after T. Only with the shared
/// clock (two own clocks cannot be compared); a claim stamped after its arrival (the clock's error) is not late.
pub fn claim_too_old(arrival_ms: u64, t_ms: u64, shared_clock: bool) -> bool {
    shared_clock && arrival_ms.saturating_sub(t_ms) > CLAIM_MAX_AGE_MS
}

/// Whether the copy-parry suppression may run (pure): the side channel linked and heard within [`LINK_FRESH_MS`].
pub fn sole_link_live(linked: bool, heard_ago_ms: Option<u64>) -> bool {
    linked && heard_ago_ms.is_some_and(|ago| ago <= LINK_FRESH_MS)
}

/// Whether a play starting at `start_ms` is a parried reaction (pure): a parry mark on that enemy at most
/// [`LEAD_MATCH_MS`] after the start (the two clocks of one frame) and at most [`PARRY_START_NEAR_MS`] before it.
pub fn parry_near_start(marks: &[u64], start_ms: u64) -> bool {
    marks.iter().any(|&m| m <= start_ms.saturating_add(u64::from(LEAD_MATCH_MS)) && m.saturating_add(PARRY_START_NEAR_MS) >= start_ms)
}

// ---- crit co-op: hits on a thrown enemy and its window (docs/plans/2026-12-09/05-crit-coop-hits-and-stance.md, PORT 162)

/// One hit at the may-hit's invincibility test of the hit test's normal-hit call (the input of [`thrown_hit_allowed`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ThrownHit {
    /// Crit co-op opens hits now: the host-synced setting, `crit_every_enemy` and a session.
    pub gate_on: bool,
    /// Live switch `crit_thrown_hits`.
    pub switch_on: bool,
    /// The hit test's normal-hit call of the may-hit (not its parry, force-parry or bullet calls).
    pub normal_hit: bool,
    /// The attacker is a `PlayerIns` (this player or a partner's copy).
    pub attacker_player: bool,
    /// The attacker is the enemy's thrower (by its handle, or a player whose own throw node says thrower).
    pub by_thrower: bool,
    pub victim_player: bool,
    pub victim_friendly: bool,
    /// The enemy's throw node state (4/6: thrown).
    pub throw: u8,
}

/// Whether the other player's hit goes past the may-hit's invincibility test of a thrown enemy (pure, decision 1): the
/// gate_verdict case only, while the enemy is thrown (4/6); everything else keeps the game's answer.
pub fn thrown_hit_allowed(v: ThrownHit) -> bool {
    v.gate_on && v.switch_on && v.normal_hit && v.attacker_player && !v.by_thrower && !v.victim_player && !v.victim_friendly && matches!(v.throw, 4 | 6)
}

/// The crit window after a get-up is closed at the latest this long after the get-up (a guard: bit 3 is the crit's
/// own TAE flag, so it normally drops well before).
pub const CRIT_WINDOW_MAX_MS: u64 = 8_000;

/// Whether an enemy's crit window is open this frame (pure, decision 3): while it is thrown (node 4/6), then while the
/// crit flag (action-modifier bit 3, action 67) stays up after the get-up; a window once closed opens again only with a
/// new throw (no fixed tail).
pub fn crit_window_open(node: u8, bit3: bool, was_open: bool) -> bool {
    matches!(node, 4 | 6) || (was_open && bit3)
}

/// The first of the game's tests that would refuse a hit on a thrown enemy, as the probe predicts it from the same
/// fields (static, 2.7.2.0, PORT item 162: the hit test `0x14044AF50`'s early exits and the may-hit `0x1404449D0`'s
/// invincibility test, the victim's vtable slot `+0x1D8`, `0x1403F3DC0` for enemies).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HitExit {
    /// The victim's `ChrIns+0x538` bit 3 (a debug flag word).
    Debug,
    /// The damage struct's `+0x54` reads 3.
    Kind3,
    /// The struct's kind (`+0x34`) is 0x40 or more: the parry block, not the normal hit.
    Parry,
    /// Action-modifier bit 0 (perfect invincibility), 1 (dodging), 5 (pve-only i-frames) or 4 (jump frames).
    Invincible(u8),
    /// `ChrIns+0x1C5` bit 4.
    ChrFlag,
    /// The action-flag module's `+0x210` bit 0.
    Flag210,
    /// None of these: the hit reaches the team test and slot 7.
    None,
}

impl HitExit {
    /// The probe's counter index (0..=8) and its words.
    pub fn index(self) -> usize {
        match self {
            HitExit::Debug => 0,
            HitExit::Kind3 => 1,
            HitExit::Parry => 2,
            HitExit::Invincible(0) => 3,
            HitExit::Invincible(1) => 4,
            HitExit::Invincible(5) => 5,
            HitExit::Invincible(_) => 6,
            HitExit::ChrFlag => 7,
            HitExit::Flag210 => 8,
            HitExit::None => 9,
        }
    }

    pub const COUNT: usize = 10;

    pub fn words_at(i: usize) -> &'static str {
        ["debug flag", "kind 3", "parry kind", "bit 0 (perfect invincibility)", "bit 1 (dodging)", "bit 5 (pve-only i-frames)", "bit 4 (jump frames)", "chr flag 0x1C5", "flag 0x210", "none"]
            .get(i)
            .copied()
            .unwrap_or("?")
    }
}

/// The predicted exit (pure), in the game's order: the hit test's debug and kind tests, the parry kind, then the
/// may-hit's invincibility test (bit 0, the chr flag, bit 1, bit 5, bit 4; bits 4 and 5 are conditional in the game, so
/// they are "would refuse" at most), then the action-flag module's `+0x210` bit 0.
pub fn hit_exit(debug_flags: u32, kind54: u32, kind34: i32, word: u64, chr_1c5: u8, flag210: u8) -> HitExit {
    if debug_flags & 8 != 0 {
        HitExit::Debug
    } else if kind54 == 3 {
        HitExit::Kind3
    } else if kind34 >= 0x40 {
        HitExit::Parry
    } else if word & 1 != 0 {
        HitExit::Invincible(0)
    } else if chr_1c5 & 0x10 != 0 {
        HitExit::ChrFlag
    } else if word & 2 != 0 {
        HitExit::Invincible(1)
    } else if word & 0x20 != 0 {
        HitExit::Invincible(5)
    } else if word & 0x10 != 0 {
        HitExit::Invincible(4)
    } else if flag210 & 1 != 0 {
        HitExit::Flag210
    } else {
        HitExit::None
    }
}

/// The stance an opened hit leaves in (pure, decision 4): with `crit_stance_kept` on the stance damage is zeroed (the
/// HP damage is untouched), so it takes 0; off, its own value.
pub fn opened_stance(stance_damage: f32, kept: bool) -> f32 {
    if kept { 0.0 } else { stance_damage.max(0.0) }
}

/// docs/plans/2026-12-09b/08-crit-hit-keeps-the-throw.md decision 1 (live switch `crit_hit_no_release`, PORT item 177):
/// whether an opened hit's release byte (damage struct +0x24, which the real apply `0x140449E10` hands to the victim's
/// throw module when the hit starts no throw and its +0x70 is negative: thrown states 4 / 6 go to 0) is kept at 0
/// (pure). Only an opened hit (another player's, not the thrower's) on an enemy thrown now; the thrower's own riposte
/// damage, a get-up hit and the switch off keep the game's byte.
pub fn release_byte_kept(switch_on: bool, opened: bool, throw_state: u8) -> bool {
    switch_on && opened && matches!(throw_state, 4 | 6)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hit_stack_closes_a_hit_when_a_shallower_entry_comes_and_gives_a_send_to_the_innermost_open_hit() {
        let mut s: HitStack<(u32, Vec<u8>)> = HitStack::default();
        // The outer hit at 0x1000; a nested slot-7 call inside it at 0x0F00 (the mount's damage module).
        assert!(s.enter(0x1000, (1, vec![])).is_empty());
        assert!(s.enter(0x0F00, (2, vec![])).is_empty());
        // A send deep inside the nested call belongs to it.
        assert!(s.send(0x0E00, |h| h.1.push(0x0F)).is_empty());
        // A send after the nested call returned (back above its entry) closes it and goes to the outer hit.
        let closed = s.send(0x0F80, |h| h.1.push(0x57));
        assert_eq!(closed, vec![(2, vec![0x0F])]);
        // A new hit at the outer's own depth: the outer has returned.
        let closed = s.enter(0x1000, (3, vec![]));
        assert_eq!(closed, vec![(1, vec![0x57])]);
        // A shallower entry closes everything below it, innermost first.
        assert!(s.enter(0x0F00, (4, vec![])).is_empty());
        let closed = s.enter(0x2000, (5, vec![]));
        assert_eq!(closed.iter().map(|h| h.0).collect::<Vec<_>>(), vec![4, 3]);
        // A send with no hit open goes nowhere.
        let mut s: HitStack<u32> = HitStack::default();
        let mut asked = false;
        assert!(s.send(0x100, |_| asked = true).is_empty());
        assert!(!asked);
        // The frame end takes what is asked for.
        s.enter(0x1000, 1);
        s.enter(0x0F00, 2);
        assert_eq!(s.drain_where(|h| *h == 1), vec![1]);
        assert_eq!(s.len(), 1);
        assert_eq!(s.drain_where(|_| true), vec![2]);
        assert!(s.is_empty());
    }

    /// Review of spec 01: a hit whose return slot changed has returned; it and every hit inside it close, so a later send
    /// from a deeper stack in the same frame is not given to it.
    #[test]
    fn a_hit_whose_return_slot_changed_closes_with_the_hits_inside_it() {
        let mut s: HitStack<(u32, bool, Vec<u8>)> = HitStack::default();
        s.enter(0x1000, (1, false, vec![]));
        s.enter(0x0F00, (2, false, vec![]));
        s.enter(0x0E00, (3, false, vec![]));
        assert!(s.close_returned(|h| h.1).is_empty(), "nothing returned");
        // The middle hit's slot changed: it and the innermost close (innermost first); the outer stays open.
        let mut s2: HitStack<(u32, bool, Vec<u8>)> = HitStack::default();
        s2.enter(0x1000, (1, false, vec![]));
        s2.enter(0x0F00, (2, true, vec![]));
        s2.enter(0x0E00, (3, false, vec![]));
        let closed = s2.close_returned(|h| h.1);
        assert_eq!(closed.iter().map(|h| h.0).collect::<Vec<_>>(), vec![3, 2]);
        assert_eq!(s2.len(), 1);
        // A deep send after that goes to the outer hit, not to the returned ones.
        assert!(s2.send(0x0D00, |h| h.2.push(0x0F)).is_empty());
        assert_eq!(s2.drain_where(|_| true), vec![(1, false, vec![0x0F])]);
        assert_eq!(s.len(), 3);
        // Only the hit's own types are its sends.
        assert!(HIT_SEND_TYPES.iter().all(|t| TRACE_TYPES.contains(t)));
        assert!(HIT_RECORD_TYPES.iter().all(|t| HIT_SEND_TYPES.contains(t)));
        assert!(!HIT_SEND_TYPES.contains(&0x04) && !HIT_SEND_TYPES.contains(&0x12));
    }

    #[test]
    fn categories_follow_the_games_numbering() {
        assert_eq!(category(false, false, false, false, true), 0, "nothing");
        assert_eq!(category(true, true, false, true, true), 1, "the main player, whatever its event id");
        assert_eq!(category(true, false, true, false, false), 2, "a player character with a small event id");
        assert_eq!(category(true, false, false, true, true), 3, "another player's character this game runs");
        assert_eq!(category(true, false, false, true, false), 4, "another player copy");
        assert_eq!(category(true, false, false, false, true), 5, "another character run here");
        assert_eq!(category(true, false, false, false, false), 6, "a copy");
        assert!(special_event_id(1) && special_event_id(9997));
        assert!(!special_event_id(0) && !special_event_id(9998) && !special_event_id(-1));
        assert!(player_event_id(10_000_000) && player_event_id(10_000_039));
        assert!(!player_event_id(9_999_999) && !player_event_id(10_000_040) && !player_event_id(0));
        assert_eq!(table_index(1, 6), Some(13));
        assert_eq!(table_index(6, 1), Some(43));
        assert_eq!(table_index(7, 0), None);
    }

    #[test]
    fn the_combat_set_keeps_the_eight_newest_and_forgets_after_ten_seconds() {
        let mut set = CombatSet::new();
        for h in 0..10u64 {
            set.touch(h, 1_000 + h);
        }
        let now: Vec<u64> = set.active(2_000).collect();
        assert_eq!(now, (2..10).collect::<Vec<_>>(), "the eight newest");
        // A touch of a kept one makes it the newest, nothing new is pushed out.
        set.touch(2, 5_000);
        assert_eq!(set.active(5_000).count(), 8);
        assert!(set.contains(2, 15_000));
        // Ten seconds after their last touch the others are gone; 2 stays until 15 s.
        assert_eq!(set.active(11_010).collect::<Vec<_>>(), vec![2]);
        assert_eq!(set.active(15_001).count(), 0);
        set.touch(7, 20_000);
        set.clear();
        assert_eq!(set.active(20_000).count(), 0);
    }

    #[test]
    fn a_line_budget_caps_per_second_and_per_scope_with_one_cap_line_and_starts_again_at_a_new_scope() {
        let mut b = LineBudget::new(20, 300);
        let first: Vec<EventStep> = (0..25).map(|_| b.take(1_000)).collect();
        assert_eq!(first.iter().filter(|s| **s == EventStep::Write).count(), 20, "20 a second");
        assert!(!first.contains(&EventStep::Cap));
        // The scope's 300: then one cap line, then quiet.
        let mut steps = Vec::new();
        for s in 2..40u64 {
            for _ in 0..20 {
                steps.push(b.take(s * 1000));
            }
        }
        assert_eq!(steps.iter().filter(|s| **s == EventStep::Write).count(), 280);
        assert_eq!(steps.iter().filter(|s| **s == EventStep::Cap).count(), 1);
        assert!(!b.session_full());
        // A new scope (a fight began, a load ended): lines again.
        b.new_scope();
        assert_eq!(b.take(100_000), EventStep::Write);
        // The session's safety cap: ten scopes' worth, one cap line, then nothing even in a new scope.
        let mut b = LineBudget::new(1_000, 10);
        let mut steps = Vec::new();
        for scope in 0..12u64 {
            b.new_scope();
            for i in 0..12u64 {
                steps.push(b.take(scope * 100_000 + i));
            }
        }
        assert_eq!(steps.iter().filter(|s| **s == EventStep::Write).count(), b.session_max() as usize);
        assert!(b.session_full());
        b.new_scope();
        assert_eq!(b.take(10_000_000), EventStep::Quiet);
        // Ten scope caps and the session's one.
        assert_eq!(steps.iter().filter(|s| **s == EventStep::Cap).count(), 11);
        assert_eq!(b.per_scope(), 10);
    }

    #[test]
    fn in_combat_opens_for_a_fight_or_ten_seconds_after_a_hit() {
        assert!(in_combat(true, 50_000, None));
        assert!(!in_combat(false, 50_000, None));
        assert!(in_combat(false, 50_000, Some(40_000)));
        assert!(!in_combat(false, 50_001, Some(40_000)));
        assert!(in_combat(false, 50_000, Some(50_000)));
    }

    #[test]
    fn gaps_report_the_median_and_the_longest() {
        let mut g = Gaps::default();
        assert_eq!(g.summary(0), None);
        for t in [0u64, 83, 166, 249, 400, 483] {
            g.note(10_000 + t);
        }
        assert_eq!(g.summary(10_500), Some((83, 151, 6)));
        // Out of the window the old ones do not count.
        assert_eq!(g.summary(15_200), Some((151, 151, 3)));
        assert_eq!(g.summary(15_300), Some((83, 83, 2)));
        assert_eq!(g.summary(20_000), None);
        g.clear();
        assert_eq!(g.summary(10_500), None);
    }

    fn record(first: u32, high: u16, low: u8, short: i16) -> Vec<u8> {
        let mut r = Vec::new();
        r.extend_from_slice(&first.to_le_bytes());
        r.extend_from_slice(&high.to_le_bytes());
        r.push(low);
        r.extend_from_slice(&[0xAA; 8]);
        r.extend_from_slice(&((0x0123u32 << 20) | u32::from(short as u16)).to_le_bytes());
        if short >= 0 {
            r.extend_from_slice(&[0xBB; 16]);
        }
        r
    }

    #[test]
    fn the_sync_walk_reads_both_record_lengths_and_drops_a_walk_that_does_not_end_at_the_length() {
        let mut msg = vec![2u8];
        msg.extend(record(0x0102_0304, 0x0010, 3, -1));
        msg.extend(record(0x0A0B_0C0D, 0x0020, 5, 7));
        assert_eq!(msg.len(), 1 + 19 + 35);
        let handles = walk_sync_records(&msg).expect("an exact walk");
        assert_eq!(handles, vec![0x0102_0304 | ((0x10u64 << 3 | 3) << 32), 0x0A0B_0C0D | ((0x20u64 << 3 | 5) << 32)]);
        // One byte too many or too few: dropped.
        let mut long = msg.clone();
        long.push(0);
        assert_eq!(walk_sync_records(&long), None);
        assert_eq!(walk_sync_records(&msg[..msg.len() - 1]), None);
        // A count that promises more records than there are.
        let mut more = msg.clone();
        more[0] = 3;
        assert_eq!(walk_sync_records(&more), None);
        assert_eq!(walk_sync_records(&[0]), None, "no records");
        assert_eq!(walk_sync_records(&[]), None);
    }

    #[test]
    fn set_indexes_are_read_only_when_the_masks_are_plain() {
        // The index bits under a mask apart from the shifted part and the kind bits.
        assert_eq!(plain_set_index(0x7FF, 0xFF, 16, 0xFFFF), Some(0x7FF));
        assert_eq!(plain_set_index(0x123, 0xFF, 16, 0xFFFF), Some(0x123));
        // A mask that overlaps the shifted part or the kind bits: unknown.
        assert_eq!(plain_set_index(0x123, 0xFF, 8, 0xFFFF), None);
        assert_eq!(plain_set_index(0x123, 0xFF, 24, 0xFFFF), None, "the shifted part reaches the kind bits");
        assert_eq!(plain_set_index(0x123, 0, 0, 0), None, "masks not set yet");
        // The open-field table: the one kind-1 entry with the first word and the index bits.
        let table: Vec<(u64, u32)> = vec![
            ((7u64 << 32) | 0x1003_0005, 40),
            ((7u64 << 32) | 0x1003_0006, 41),
            ((8u64 << 32) | 0x1003_0005, 42),
            ((7u64 << 32) | 0x2003_0005, 43),
        ];
        let at = |i: usize| table.get(i).copied();
        assert_eq!(open_field_find(table.len(), at, 7, 5, 0xFFFF), Some(40));
        assert_eq!(open_field_find(table.len(), at, 8, 5, 0xFFFF), Some(42));
        assert_eq!(open_field_find(table.len(), at, 7, 9, 0xFFFF), None, "no entry");
        assert_eq!(open_field_find(table.len(), at, 7, 5, 0xFF00), None, "two entries match a narrow mask");
        assert_eq!(open_field_find(table.len() + 1, at, 7, 5, 0xFFFF), None, "an entry that cannot be read");
    }

    const A: u64 = 0x1100_0000_0000_0001;
    const B: u64 = 0x1100_0000_0000_0002;
    const ALL_FOUR: u8 = caps::ALL;

    #[test]
    fn every_game_needs_each_roster_member_and_this_game() {
        let mut h = Hellos::default();
        let roster = [A, B];
        // This game off: whatever the others say.
        assert_eq!(every_game(caps::FAST_ENEMY, 0, &roster, &h, 0), Err(NotAll::OwnOff));
        assert_eq!(every_game(caps::FAST_ENEMY, caps::CLAIM_LOG, &roster, &h, 0), Err(NotAll::OwnOff));
        // Nobody else: off, named.
        assert_eq!(every_game(caps::FAST_ENEMY, ALL_FOUR, &[], &h, 0), Err(NotAll::NoOtherPlayer));
        // The first member missing is named, in the roster's order.
        assert_eq!(every_game(caps::FAST_ENEMY, ALL_FOUR, &roster, &h, 0), Err(NotAll::Unheard(A)));
        h.heard(A, ALL_FOUR, 0);
        assert_eq!(every_game(caps::FAST_ENEMY, ALL_FOUR, &roster, &h, 10), Err(NotAll::Unheard(B)));
        h.heard(B, caps::CLAIM_LOG, 0);
        assert_eq!(every_game(caps::FAST_ENEMY, ALL_FOUR, &roster, &h, 10), Err(NotAll::Lacks(B)));
        h.heard(B, caps::FAST_ENEMY | caps::ENEMY_FLOOR, 20);
        assert_eq!(every_game(caps::FAST_ENEMY, ALL_FOUR, &roster, &h, 30), Ok(()));
        // A member who lacks the bit ahead of one unheard is named first (the roster's order).
        let roster = [B, A, 99];
        assert_eq!(every_game(caps::CLAIM_LOG, ALL_FOUR, &roster, &h, 30), Err(NotAll::Lacks(B)));
    }

    #[test]
    fn a_stale_hello_no_longer_counts() {
        let mut h = Hellos::default();
        h.heard(A, ALL_FOUR, 1_000);
        assert_eq!(h.fresh(A, 1_000 + HELLO_FRESH_MS), Some(ALL_FOUR));
        assert_eq!(h.fresh(A, 1_001 + HELLO_FRESH_MS), None);
        assert_eq!(every_game(caps::FAST_ENEMY, ALL_FOUR, &[A], &h, 1_000 + HELLO_FRESH_MS), Ok(()));
        assert_eq!(every_game(caps::FAST_ENEMY, ALL_FOUR, &[A], &h, 1_001 + HELLO_FRESH_MS), Err(NotAll::Unheard(A)));
        assert!(pair(caps::PARRY_APPLY, ALL_FOUR, A, &h, 1_000 + HELLO_FRESH_MS));
        assert_eq!(pair_why(caps::PARRY_APPLY, ALL_FOUR, A, &h, 1_001 + HELLO_FRESH_MS), Pair::Unheard);
        // Heard again: back on, and it counts as new (answered at once).
        assert!(h.heard(A, ALL_FOUR, 200_000));
        assert!(pair(caps::PARRY_APPLY, ALL_FOUR, A, &h, 200_000));
        h.clear();
        assert_eq!(h.fresh(A, 200_000), None);
    }

    /// Spec 03 review: a member that left the roster is unheard when it comes back, even within the 90 s a hello stays
    /// fresh; the others' hellos are kept.
    #[test]
    fn a_forgotten_hello_is_unheard_until_said_again() {
        let mut h = Hellos::default();
        h.heard(A, ALL_FOUR, 0);
        h.heard(B, ALL_FOUR, 0);
        h.forget(B);
        assert_eq!(h.fresh(B, 1_000), None);
        assert_eq!(h.fresh(A, 1_000), Some(ALL_FOUR));
        assert_eq!(every_game(caps::FAST_ENEMY, ALL_FOUR, &[A, B], &h, 1_000), Err(NotAll::Unheard(B)));
        assert!(h.heard(B, ALL_FOUR, 2_000), "its next hello counts as new (answered at once)");
        assert_eq!(every_game(caps::FAST_ENEMY, ALL_FOUR, &[A, B], &h, 2_000), Ok(()));
        h.forget(99);
    }

    #[test]
    fn a_third_player_without_a_hello_turns_every_game_off_but_leaves_the_pair() {
        let mut h = Hellos::default();
        let third = 0x1100_0000_0000_0003;
        h.heard(A, ALL_FOUR, 0);
        let roster = [A, third];
        assert_eq!(every_game(caps::FAST_ENEMY, ALL_FOUR, &roster, &h, 5), Err(NotAll::Unheard(third)));
        assert!(pair(caps::PARRY_APPLY, ALL_FOUR, A, &h, 5));
        assert!(pair(caps::CLAIM_LOG, ALL_FOUR, A, &h, 5));
        assert!(!pair(caps::PARRY_APPLY, ALL_FOUR, third, &h, 5));
    }

    #[test]
    fn a_pair_needs_the_bit_on_both_sides() {
        let mut h = Hellos::default();
        h.heard(A, caps::CLAIM_LOG, 0);
        assert_eq!(pair_why(caps::PARRY_APPLY, ALL_FOUR, A, &h, 1), Pair::PeerLacks);
        assert_eq!(pair_why(caps::CLAIM_LOG, ALL_FOUR, A, &h, 1), Pair::Both);
        assert_eq!(pair_why(caps::CLAIM_LOG, caps::PARRY_APPLY, A, &h, 1), Pair::OwnOff);
        assert_eq!(pair_why(caps::CLAIM_LOG, 0, B, &h, 1), Pair::OwnOff);
        assert_eq!(pair_why(caps::CLAIM_LOG, ALL_FOUR, B, &h, 1), Pair::Unheard);
        assert!(!pair(caps::PARRY_APPLY, ALL_FOUR, A, &h, 1));
        assert!(pair(caps::CLAIM_LOG, caps::CLAIM_LOG, A, &h, 1));
    }

    #[test]
    fn hello_words_round_trip_and_reject_junk() {
        // Every mask of known bits (spec 2026-12-08/04's INTRO_WALKER 32 leaves 16 unassigned in this copy).
        for mask in (0..=caps::ALL).filter(|m| m & !caps::ALL == 0) {
            assert_eq!(parse_hello(&hello_text(mask)), Some(mask));
        }
        assert_eq!(parse_hello(" combat1  15 "), Some(15));
        // A later build's bits are dropped, not refused.
        assert_eq!(parse_hello("combat1 255"), Some(caps::ALL));
        for junk in ["", "combat1", "combat1 x", "combat1 256", "combat1 -1", "combat1 3 4", "combat2 3", "3", "12345"] {
            assert_eq!(parse_hello(junk), None, "{junk:?}");
        }
        // The words never carry anything but the tag and the number.
        assert_eq!(hello_text(15), "combat1 15");
        assert_eq!(caps::names(0), "nothing");
        assert_eq!(
            caps::names(caps::ALL),
            "fast enemy sync, enemy floor, claim logging, parry claims, one parry verdict, intro by the walker, parry reaction"
        );
        assert_eq!(caps::names(caps::INTRO_WALKER), "intro by the walker");
        assert_eq!(caps::names(caps::PARRY_SOLE), "one parry verdict");
        assert_eq!(caps::names(caps::CLAIM_LOG | caps::PARRY_APPLY), "claim logging, parry claims");
    }

    #[test]
    fn a_new_or_changed_hello_is_answered_at_once_and_resets_the_quiet_count() {
        let mut h = Hellos::default();
        let mut clock = HelloClock::default();
        let roster = [A];
        assert!(clock.due(&roster, &h, 0));
        for t in 0..3u64 {
            clock.sent(&roster, &roster, &h, t * HELLO_UNHEARD_EVERY_MS);
        }
        assert_eq!(clock.tries(A), 3);
        assert_eq!(clock.newly_quiet(&roster, &h, 3 * HELLO_UNHEARD_EVERY_MS), [A]);
        // New: answer at once, and the member's count starts again.
        assert!(h.heard(A, caps::CLAIM_LOG, 40_000));
        clock.heard(A);
        assert_eq!(clock.tries(A), 0);
        // The same mask again while fresh: no answer.
        assert!(!h.heard(A, caps::CLAIM_LOG, 50_000));
        // Heard members are never named quiet.
        assert!(clock.newly_quiet(&roster, &h, 50_000).is_empty());
        // Changed: answer at once.
        assert!(h.heard(A, caps::CLAIM_LOG | caps::PARRY_APPLY, 60_000));
        assert!(!h.heard(A, caps::CLAIM_LOG | caps::PARRY_APPLY, 61_000));
        // A withdrawal to 0 is a change too.
        assert!(h.heard(A, 0, 62_000));
        assert_eq!(h.fresh(A, 62_000), Some(0));
        assert!(!pair(caps::CLAIM_LOG, ALL_FOUR, A, &h, 62_000));
    }

    #[test]
    fn the_hello_clock_slows_after_three_silent_tries_and_restarts_at_a_roster_change() {
        let h = Hellos::default();
        let mut clock = HelloClock::default();
        let roster = [A];
        let mut now = 0;
        for i in 1..=3 {
            assert!(clock.due(&roster, &h, now));
            clock.sent(&roster, &roster, &h, now);
            assert!(!clock.due(&roster, &h, now + HELLO_UNHEARD_EVERY_MS - 1) || i == 3);
            // Nobody is named quiet before the third hello's answer window has passed.
            assert!(clock.newly_quiet(&roster, &h, now + HELLO_UNHEARD_EVERY_MS - 1).is_empty());
            now += HELLO_UNHEARD_EVERY_MS;
        }
        // The third hello unanswered for its window: named once.
        assert_eq!(clock.newly_quiet(&roster, &h, now), [A]);
        assert!(clock.newly_quiet(&roster, &h, now + 1).is_empty());
        // After three silent tries: every 5 minutes.
        assert_eq!(clock.every_ms(&roster, &h, now), HELLO_QUIET_EVERY_MS);
        assert!(!clock.due(&roster, &h, now));
        assert!(clock.due(&roster, &h, 2 * HELLO_UNHEARD_EVERY_MS + HELLO_QUIET_EVERY_MS));
        // The fourth try names nobody again.
        clock.sent(&roster, &roster, &h, now);
        assert!(clock.newly_quiet(&roster, &h, now + HELLO_QUIET_EVERY_MS).is_empty());
        // A roster change: at once, and back to every 10 s.
        clock.restart();
        assert!(clock.due(&[A, B], &h, now));
        assert_eq!(clock.every_ms(&[A, B], &h, now), HELLO_UNHEARD_EVERY_MS);
        // Every member heard: every 60 s; a heard member keeps 60 s even beside a quiet one.
        let mut h = Hellos::default();
        h.heard(A, caps::CLAIM_LOG, now);
        assert_eq!(clock.every_ms(&[A], &h, now), HELLO_EVERY_MS);
        let mut quiet_clock = HelloClock::default();
        for t in 0..3 {
            quiet_clock.sent(&[B], &[B], &Hellos::default(), t);
        }
        assert_eq!(quiet_clock.every_ms(&[B], &h, now), HELLO_QUIET_EVERY_MS);
        assert_eq!(quiet_clock.every_ms(&[A, B], &h, now), HELLO_EVERY_MS);
        // A heard member's count does not grow.
        clock.sent(&[A], &[A], &h, now);
        assert_eq!(clock.tries(A), 0);
        // Nobody else in the roster: the unheard rate (nothing is sent then anyway).
        assert_eq!(clock.every_ms(&[], &h, now), HELLO_UNHEARD_EVERY_MS);
    }

    #[test]
    fn a_member_still_loading_is_not_counted_and_is_named_quiet_only_after_its_third_answer_window() {
        // Review finding 2026-12-07: a build 24 guest in a 30 s join load was named "an older build?" as the host's
        // third hello went out.
        let h = Hellos::default();
        let mut clock = HelloClock::default();
        let roster = [A];
        let mut now = 0;
        // The guest is in the host's roster but still loading: hellos go out every 10 s, nothing is counted.
        for _ in 0..6 {
            assert!(clock.due(&roster, &h, now));
            clock.sent(&roster, &[], &h, now);
            assert_eq!(clock.tries(A), 0);
            assert!(clock.newly_quiet(&roster, &h, now).is_empty());
            now += HELLO_UNHEARD_EVERY_MS;
        }
        assert_eq!(clock.every_ms(&roster, &h, now), HELLO_UNHEARD_EVERY_MS);
        // In the world and answering: heard, never named.
        let mut heard = Hellos::default();
        heard.heard(A, caps::CLAIM_LOG, now + 100);
        clock.heard(A);
        clock.sent(&roster, &roster, &heard, now + 200);
        assert!(clock.newly_quiet(&roster, &heard, now + 60_000).is_empty());
        // In the world and silent (an older build): counted from its arrival, named 10 s after its third hello.
        let mut clock = HelloClock::default();
        for t in [0, 10_000, 20_000] {
            clock.sent(&roster, &[], &h, t);
        }
        for t in [30_000, 40_000, 50_000] {
            clock.sent(&roster, &roster, &h, t);
        }
        assert_eq!(clock.tries(A), 3);
        assert!(clock.newly_quiet(&roster, &h, 59_999).is_empty());
        assert_eq!(clock.newly_quiet(&roster, &h, 60_000), [A]);
        // A member that leaves the roster is not named; the roster's order is kept.
        let mut clock = HelloClock::default();
        for t in [0, 1, 2] {
            clock.sent(&[A, B], &[A, B], &h, t);
        }
        assert_eq!(clock.newly_quiet(&[B, A], &h, 2 + HELLO_UNHEARD_EVERY_MS), [B, A]);
        let mut clock = HelloClock::default();
        for t in [0, 1, 2] {
            clock.sent(&[A, B], &[A, B], &h, t);
        }
        assert_eq!(clock.newly_quiet(&[B], &h, 2 + HELLO_UNHEARD_EVERY_MS), [B]);
        // A restart (a roster change) or a hello heard lets the member be named again in a later episode.
        clock.restart();
        assert_eq!(clock.tries(B), 0);
        assert!(clock.newly_quiet(&[B], &h, 100_000).is_empty());
    }

    #[test]
    fn a_mask_of_zero_sends_no_hello() {
        assert_eq!(hello_mask(0, false), None);
        assert_eq!(hello_mask(caps::CLAIM_LOG, false), Some(caps::CLAIM_LOG));
        // Once offered this session, a mask going to 0 is said once (the caller clears `offered` after it).
        assert_eq!(hello_mask(0, true), Some(0));
        // Nothing built or switched on: 0.
        assert_eq!(own_caps(Offers::default()), 0);
        assert_eq!(hello_mask(own_caps(Offers::default()), false), None);
    }

    #[test]
    fn the_sender_is_due_only_when_every_game_can_from_its_own_site_and_no_load_is_near() {
        assert!(enemy_sync_due(true, false, true));
        // The player sync's call (another site) keeps the game's own answer.
        assert!(!enemy_sync_due(true, false, false));
        // A game that cannot take it, or a load near: the game's own 83 ms.
        assert!(!enemy_sync_due(false, false, true));
        assert!(!enemy_sync_due(true, true, true));
        assert!(!enemy_sync_due(false, true, false));
    }

    #[test]
    fn the_expected_gap_is_whole_frames_of_enemies_over_the_limit() {
        // n <= L: every frame; n = L + 1: every other frame.
        assert_eq!(expected_gap_frames(0, 10), 1);
        assert_eq!(expected_gap_frames(1, 10), 1);
        assert_eq!(expected_gap_frames(10, 10), 1);
        assert_eq!(expected_gap_frames(11, 10), 2);
        assert_eq!(expected_gap_frames(25, 10), 3);
        // No limit read: one frame.
        assert_eq!(expected_gap_frames(25, 0), 1);
        assert_eq!(expected_gap_frames(u32::MAX, 1), u32::MAX);
    }

    #[test]
    fn a_load_pauses_until_two_seconds_after_it_was_last_seen() {
        assert!(load_near(true, None, 0));
        assert!(!load_near(false, None, 10_000));
        assert!(load_near(false, Some(10_000), 10_000));
        assert!(load_near(false, Some(10_000), 10_000 + LOAD_TAIL_MS - 1));
        assert!(!load_near(false, Some(10_000), 10_000 + LOAD_TAIL_MS));
        // A clock that reads earlier than the last sighting (never expected) counts as near.
        assert!(load_near(false, Some(10_000), 9_000));
    }

    #[test]
    fn the_own_mask_offers_only_what_its_switches_and_hooks_allow() {
        let all = Offers {
            fast_enemy_sync: true,
            timer_hook: true,
            enemy_floor: true,
            smooth_without_floor: false,
            claim_watch: true,
            hit_hook: true,
            parry_claims: true,
            claim_receiver: true,
            apply_point: true,
            apply_refused: false,
            intro_walker: true,
            sole_hook: true,
            sole_apply: true,
            sole_tripped: false,
            parry_reaction: true,
        };
        assert_eq!(own_caps(all), caps::ALL);
        // docs/plans/2026-12-09b/05: the claimed reaction needs its switch and rides on one parry verdict.
        assert_eq!(own_caps(Offers { parry_reaction: false, ..all }), caps::ALL & !caps::PARRY_REACTION);
        assert_eq!(own_caps(Offers { intro_walker: false, ..all }), caps::ALL & !caps::INTRO_WALKER);
        // Fast enemy sync needs a smooth receiving side: the floor or the proven path, never neither.
        assert_eq!(own_caps(Offers { enemy_floor: false, ..all }) & caps::FAST_ENEMY, 0);
        assert_eq!(own_caps(Offers { enemy_floor: false, ..all }) & caps::ENEMY_FLOOR, 0);
        assert_ne!(own_caps(Offers { enemy_floor: false, smooth_without_floor: true, ..all }) & caps::FAST_ENEMY, 0);
        assert_eq!(own_caps(Offers { timer_hook: false, ..all }) & caps::FAST_ENEMY, 0);
        assert_eq!(own_caps(Offers { fast_enemy_sync: false, ..all }), caps::ALL & !caps::FAST_ENEMY);
        // The claims need the hit hook.
        assert_eq!(own_caps(Offers { hit_hook: false, ..all }), caps::FAST_ENEMY | caps::ENEMY_FLOOR | caps::INTRO_WALKER);
        assert_eq!(own_caps(Offers { claim_watch: false, ..all }), caps::ALL & !caps::CLAIM_LOG & !caps::PARRY_SOLE & !caps::PARRY_REACTION);
        assert_eq!(own_caps(Offers { parry_claims: false, ..all }), caps::ALL & !caps::PARRY_APPLY & !caps::PARRY_SOLE & !caps::PARRY_REACTION);
        // Plan 2026-12-08/05: one parry verdict needs its two hooks, and the breaker withdraws it.
        for o in [Offers { sole_hook: false, ..all }, Offers { sole_apply: false, ..all }, Offers { sole_tripped: true, ..all }] {
            assert_eq!(own_caps(o), caps::ALL & !caps::PARRY_SOLE & !caps::PARRY_REACTION, "{o:?}");
        }
        for o in [
            Offers { claim_receiver: false, ..all },
            Offers { apply_point: false, ..all },
            Offers { apply_refused: true, ..all },
        ] {
            assert_eq!(own_caps(o), caps::ALL & !caps::PARRY_APPLY, "{o:?}");
        }
    }

    // Spec 04: parry claim logging.

    fn claim() -> FastClaim {
        FastClaim { boot: 0xDEAD_BEEF, seq: 7, handle: 0xFFFF_FFFF_0012_3456, at_ms: 1_796_696_281_386, anim: -3, into_ms: 420, reaction: None }
    }

    /// One play of `anim` from `start` (shared ms), one entry every 16 ms up to `len` ms into it.
    fn play(ring: &mut Ring, anim: i32, start: u64, len: u32) {
        let mut into = 0;
        while into <= len {
            ring.push(Entry { at_ms: start + u64::from(into), anim, into_ms: into, parryable: (300..=400).contains(&into), latched: false, throw: 0 });
            into += 16;
        }
    }

    /// docs/plans/2026-12-09b/05: `claim2` carries the copy's reaction and round-trips; `claim1` stays build 26's word;
    /// build 26's parser (a `claim1` tag and exactly six fields) never reads a `claim2`.
    #[test]
    fn a_claim_with_a_reaction_is_claim2_and_claim1_is_unchanged() {
        let c = FastClaim { reaction: Some(0x3F3), ..claim() };
        let text = claim_text(&c);
        assert!(text.starts_with("claim2 ") && text.ends_with(" 1011"), "{text}");
        assert_eq!(parse_claim(&text), Some(c));
        assert_eq!(claim_text(&claim()), "claim1 3735928559 7 ffffffff00123456 1796696281386 -3 420");
        assert_eq!(parse_claim(&claim_text(&claim())), Some(claim()));
        for junk in ["claim2 1 2 3 4 5 6", "claim2 1 2 3 4 5 6 x", "claim2 1 2 3 4 5 6 7 8", "claim3 1 2 3 4 5 6 7"] {
            assert_eq!(parse_claim(junk), None, "{junk:?}");
        }
    }

    /// docs/plans/2026-12-09b/05: the claimed reaction replaces the owner's only when both are parried ids and differ,
    /// with the switch on; the step list is build 26's with the switch off.
    #[test]
    fn the_claimed_reaction_is_used_only_over_a_parried_request() {
        assert_eq!(reaction_pick(true, 5, Some(0x3F3)), ReactionPick::Claimed(0x3F3));
        assert_eq!(reaction_pick(true, 5, Some(5)), ReactionPick::Own, "the same id");
        assert_eq!(reaction_pick(false, 5, Some(0x3F3)), ReactionPick::Own, "switch off");
        assert_eq!(reaction_pick(true, 5, None), ReactionPick::Own, "a claim1 word");
        assert_eq!(reaction_pick(true, NO_REACTION, Some(0x3F3)), ReactionPick::Own, "the game asked for nothing");
        assert_eq!(reaction_pick(true, 2, Some(5)), ReactionPick::Own, "a dying enemy's reaction stays");
        assert_eq!(reaction_pick(true, 5, Some(9)), ReactionPick::Own, "not a parried id");
        let build26 = [ApplyStep::Build, ApplyStep::ParryBytes, ApplyStep::Slot7, ApplyStep::Latch];
        assert_eq!(apply_steps(false, Some(0x3F3)), build26);
        assert_eq!(apply_steps(true, None), build26);
        assert_eq!(apply_steps(true, Some(NO_REACTION)), build26);
        assert_eq!(
            apply_steps(true, Some(5)),
            [ApplyStep::Build, ApplyStep::ParryBytes, ApplyStep::Slot7, ApplyStep::ClaimedReaction, ApplyStep::Latch]
        );
    }

    /// docs/plans/2026-12-09b/05: a trace reads the pending reaction at the first tick, ends at the next animation (or
    /// the enemy gone, or 3 s), and counts parries per enemy.
    #[test]
    fn a_parry_trace_ends_at_the_next_animation() {
        let mut t = ParryTrace { handle: 0x10, at_ms: 1_000, after_slot9: 5, state: 0, anim: 3_000, after_slot7: None, next: None, count: 1 };
        assert!(!t.step(1_010, Some(5), Some(3_000)));
        assert!(!t.step(1_020, Some(NO_REACTION), Some(3_000)), "the first read stays");
        assert_eq!(t.after_slot7, Some((5, 10)));
        assert!(t.step(1_032, None, Some(2_008_500)));
        assert_eq!(t.next, Some((2_008_500, 32)));
        assert!(t.text().contains("pending after slot9 5, after slot7 5 (read 10 ms later), parry state 0, next anim 2008500 in 32 ms, parry #1"));
        let mut quiet = ParryTrace { after_slot7: None, next: None, ..t };
        assert!(!quiet.step(3_999, Some(NO_REACTION), Some(3_000)));
        assert!(quiet.step(4_000, None, Some(3_000)));
        assert!(quiet.text().contains("after slot7 none left (2999 ms later: consumed)") && quiet.text().contains("none in 3000 ms"));
        assert!(ParryTrace { ..t }.step(1_100, None, None), "the enemy gone");
        let mut counts = Vec::new();
        assert_eq!((count_parry(&mut counts, 1), count_parry(&mut counts, 2), count_parry(&mut counts, 1)), (1, 1, 2));
        for h in 10..10 + PARRY_COUNTS_MAX as u64 {
            count_parry(&mut counts, h);
        }
        assert_eq!(counts.len(), PARRY_COUNTS_MAX);
    }

    #[test]
    fn claim_and_answer_words_round_trip_and_reject_junk() {
        let c = claim();
        assert_eq!(parse_claim(&claim_text(&c)), Some(c));
        assert!(claim_text(&c).starts_with("claim1 "));
        for junk in ["", "claim1", "claim2 1 2 3 4 5 6", "claim1 1 2 zz 4 5 6", "claim1 1 2 3 4 5", "claim1 1 2 3 4 5 6 7", "answer1 1 2 1 -", "combat1 4"] {
            assert_eq!(parse_claim(junk), None, "{junk:?}");
        }
        let outcomes = [
            Outcome::Applied,
            Outcome::AlreadyStaggered,
            Outcome::WouldApply,
            Outcome::Refused(Refuse::Dead),
            Outcome::WouldRefuse(Refuse::NoParriedReaction),
            Outcome::WouldRefuse(Refuse::NotInSession),
        ];
        for outcome in outcomes {
            for lead_ms in [None, Some(0), Some(143), Some(-25)] {
                let a = Answer { boot: 9, seq: 4_000_000_000, outcome, lead_ms };
                assert_eq!(parse_answer(&answer_text(&a)), Some(a));
            }
        }
        for r in Refuse::ALL {
            assert_eq!(Refuse::from_code(r.code()), Some(r));
            assert_eq!(Outcome::from_code(Outcome::Refused(r).code()), Some(Outcome::Refused(r)));
            assert_eq!(Outcome::from_code(Outcome::WouldRefuse(r).code()), Some(Outcome::WouldRefuse(r)));
        }
        for junk in ["", "answer1 1 2", "answer1 1 2 0 -", "answer1 1 2 200 -", "answer1 1 2 1 x", "answer1 1 2 1 - 5", "claim1 1 2 3 4 5 6"] {
            assert_eq!(parse_answer(junk), None, "{junk:?}");
        }
        let r = RiposteNote { boot: 3, seq: 8, copy_stagger_ms: Some(612), restarted: true };
        assert_eq!(parse_riposte(&riposte_text(&r)), Some(r));
        let r = RiposteNote { copy_stagger_ms: None, restarted: false, ..r };
        assert_eq!(parse_riposte(&riposte_text(&r)), Some(r));
        for junk in ["riposte1 3 8 - 2", "riposte1 3 8", "riposte1 3 8 1 0 0", "claim1 3 8 1 0"] {
            assert_eq!(parse_riposte(junk), None, "{junk:?}");
        }
        // The words name no player: numbers and the tag only.
        assert!(claim_text(&c).split_whitespace().skip(1).all(|w| w.chars().all(|ch| ch.is_ascii_hexdigit() || ch == '-')));
    }

    #[test]
    fn the_lead_is_to_the_entry_in_the_same_animation_at_the_claims_time_into_it() {
        let mut ring = Ring::default();
        // Anim 3030 from 10_000 to 11_200 (a two-swing animation: windows at 350 and 900 ms in), then anim 3033.
        play(&mut ring, 3030, 10_000, 1_200);
        play(&mut ring, 3033, 11_216, 600);
        // The parrier's copy was 352 ms into 3030 at T = 10_500: the real enemy was there at 10_352: lead 148.
        assert_eq!(ring.lead(3030, 352, 10_500), Some(148));
        // The second swing (900 ms in) at T = 11_020: the real enemy was there at 10_900: lead 120, not the first swing.
        assert_eq!(ring.lead(3030, 900, 11_020), Some(120));
        // A view ahead of the owner gives a negative lead.
        assert_eq!(ring.lead(3033, 100, 11_300), Some(-16));
        // The window (300 to 400 ms in) was set in 7 entries of that play.
        assert_eq!(ring.parryable_at(3030, 352, 10_500), Some((true, 7)));
        assert_eq!(ring.parryable_at(3030, 900, 11_020), Some((false, 7)));
        // The same animation played twice: the play nearest to T.
        let mut twice = Ring::default();
        play(&mut twice, 3030, 20_000, 800);
        play(&mut twice, 3030, 20_816, 800);
        assert_eq!(twice.lead(3030, 352, 21_280), Some(112));
        assert_eq!(twice.lead(3030, 352, 20_450), Some(98));
    }

    #[test]
    fn no_matching_entry_gives_lead_unknown_and_changes_no_outcome() {
        let mut ring = Ring::default();
        play(&mut ring, 3030, 10_000, 600);
        // Another animation, or a time into it the record never reached.
        assert_eq!(ring.lead(3040, 352, 10_500), None);
        assert_eq!(ring.lead(3030, 900, 10_950), None);
        assert_eq!(ring.parryable_at(3040, 352, 10_500), None);
        assert_eq!(ring.anims(4), vec![3030]);
        // The outcome comes from the state check alone: the same with any lead.
        let s = EnemyState::passing();
        let line = |lead_ms, record_anims| OwnerLine {
            seq: 1,
            from: "p1".to_string(),
            carrier: Carrier::Word,
            handle: 0x10,
            outcome: word_outcome(&s),
            unread: vec![],
            lead_ms,
            record_anims,
            parryable: None,
            arrival: Some((3030, 600)),
            own_parry: own_parry_words(None, 10_500),
            hits: HitCounts::default(),
            hits_from_play: false,
            boss: boss_target_words(BossSeen::NotRead, None),
        };
        let unknown = line(None, Some(ring.anims(4)));
        let known = line(Some(148), Some(vec![]));
        assert_eq!(unknown.outcome, known.outcome);
        assert_eq!(unknown.outcome, Outcome::WouldApply);
        assert!(unknown.text().contains("would apply; lead unknown (record anims 3030);"), "{}", unknown.text());
        assert!(known.text().contains("would apply; lead 148 ms;"), "{}", known.text());
        assert!(line(None, None).text().contains("lead unknown (not in the record)"));
    }

    #[test]
    fn the_ring_forgets_entries_older_than_two_seconds() {
        let mut ring = Ring::default();
        play(&mut ring, 3030, 10_000, 400);
        ring.hit(10_100, Victim::OwnPlayer);
        assert_eq!(ring.lead(3030, 96, 10_200), Some(104));
        // 2.5 s later: the old play and the hit are gone.
        play(&mut ring, 3040, 12_500, 32);
        assert_eq!(ring.lead(3030, 96, 10_200), None);
        assert_eq!(ring.hits_since(0).total(), 0);
        assert_eq!(ring.anims(4), vec![3040]);
        ring.forget(20_000);
        assert!(ring.is_empty());
    }

    #[test]
    fn hits_landed_since_the_animation_began_are_counted_with_their_victims() {
        let mut ring = Ring::default();
        play(&mut ring, 3030, 10_000, 320);
        ring.hit(10_100, Victim::Other);
        play(&mut ring, 3033, 10_400, 480);
        ring.hit(10_500, Victim::OwnPlayer);
        ring.hit(10_600, Victim::Other);
        ring.hit(10_650, Victim::Player);
        let start = ring.anim_start().unwrap();
        assert_eq!(start, 10_400);
        let c = ring.hits_since(start);
        assert_eq!((c.own, c.player, c.other, c.total()), (1, 1, 1, 3));
        assert_eq!(c.words(), "3 (own player 1, a player's copy 1, spirit or summon 1)");
        assert_eq!(ring.hits_since(10_000).total(), 4);
        assert_eq!(HitCounts::default().words(), "0 (none)");
        assert_eq!(ring.starts(10_000, 11_000), vec![(3033, 10_400)]);
    }

    /// Cross review of build 24: the word reaches the owner after its enemy has moved on to the combo's next animation;
    /// the hit the claimed swing landed (before that animation began) is still counted, from the claimed play's start.
    #[test]
    fn the_owners_hit_count_starts_at_the_claimed_play_not_the_animation_at_arrival() {
        let mut ring = Ring::default();
        // Hit 1 of the combo (3030) strikes a spirit ash at 10_250; the parry on the copy was at 336 ms into it.
        play(&mut ring, 3030, 10_000, 480);
        ring.hit(10_250, Victim::Other);
        // When the word arrives the owner's enemy is in hit 2 (3031), which began at 10_500.
        play(&mut ring, 3031, 10_500, 160);
        ring.hit(10_620, Victim::OwnPlayer);
        assert_eq!(ring.hits_since(ring.anim_start().unwrap()).total(), 1, "the animation at arrival leaves the parried swing's hit out");
        assert_eq!(ring.play_start(3030, 336, 10_450), Some(10_000));
        let (hits, from_play) = ring.claim_hits(3030, 336, 10_450);
        assert!(from_play);
        assert_eq!((hits.other, hits.own, hits.total()), (1, 1, 2));
        // A claimed play not in the record: the animation at arrival, named in the line.
        let (hits, from_play) = ring.claim_hits(3099, 336, 10_450);
        assert!(!from_play);
        assert_eq!(hits.total(), 1);
        let line = |hits_from_play| OwnerLine {
            seq: 4,
            from: "p1".to_string(),
            carrier: Carrier::Word,
            handle: 0x40,
            outcome: word_outcome(&EnemyState::passing()),
            unread: vec![],
            lead_ms: None,
            record_anims: None,
            parryable: None,
            arrival: None,
            own_parry: own_parry_words(None, 10_450),
            hits,
            hits_from_play,
            boss: boss_target_words(BossSeen::NotRead, None),
        };
        assert!(line(true).text().contains("; hits since the claimed play began 1 ("), "{}", line(true).text());
        assert!(line(false).text().contains("; hits since its anim at arrival began 1 (own player 1) (claimed play not in the record);"), "{}", line(false).text());
    }

    #[test]
    fn the_boss_target_is_named_as_boss_watch_last_read_it_and_changes_no_outcome() {
        assert_eq!(boss_target_words(BossSeen::ThisPlayer, Some(400)), "this player (read 400 ms before)");
        // A peer's copy is named by that peer's tag (two guests' copies are told apart; no Steam ID in the line).
        let (a, b) = (0x0110_0001_0000_00a1_u64, 0x0110_0001_0000_00b2_u64);
        let tag_a = crate::diagnostics::peer_tag(a);
        assert_ne!(tag_a, crate::diagnostics::peer_tag(b));
        assert_eq!(boss_target_words(BossSeen::PeerCopy(a), Some(20)), format!("peer copy {tag_a} (read 20 ms before)"));
        assert_ne!(boss_target_words(BossSeen::PeerCopy(a), None), boss_target_words(BossSeen::PeerCopy(b), None));
        assert!(!boss_target_words(BossSeen::PeerCopy(a), None).contains(&format!("{a}")));
        assert_eq!(boss_target_words(BossSeen::NoTarget, None), "none");
        assert_eq!(boss_target_words(BossSeen::NotRead, Some(5)), "not read");
        let s = EnemyState::passing();
        let mut outcomes = Vec::new();
        for seen in [BossSeen::ThisPlayer, BossSeen::PeerCopy(a), BossSeen::NoTarget, BossSeen::Other, BossSeen::Unknown, BossSeen::NotRead] {
            let l = OwnerLine {
                seq: 2,
                from: "p1".to_string(),
                carrier: Carrier::Fast,
                handle: 0x20,
                outcome: word_outcome(&s),
                unread: vec![],
                lead_ms: Some(130),
                record_anims: Some(vec![]),
                parryable: Some((true, 6)),
                arrival: None,
                own_parry: own_parry_words(Some(900), 1_000),
                hits: HitCounts::default(),
                hits_from_play: true,
                boss: boss_target_words(seen, Some(300)),
            };
            assert!(l.text().ends_with(&format!("boss target {}", boss_target_words(seen, Some(300)))), "{}", l.text());
            outcomes.push(l.outcome);
        }
        assert!(outcomes.iter().all(|o| *o == Outcome::WouldApply));
    }

    #[test]
    fn a_word_gets_the_same_state_check_as_a_fast_claim_but_only_as_a_would() {
        assert_eq!(word_outcome(&EnemyState::passing()), Outcome::WouldApply);
        let p = EnemyState::passing();
        let cases: [(EnemyState, Refuse); 17] = [
            (EnemyState { in_session: false, ..p }, Refuse::NotInSession),
            (EnemyState { in_apply_task: false, ..p }, Refuse::NotInApplyTask),
            (EnemyState { loading: true, ..p }, Refuse::Loading),
            (EnemyState { resolves: false, ..p }, Refuse::Gone),
            (EnemyState { not_player: false, ..p }, Refuse::Gone),
            (EnemyState { runs_here: false, ..p }, Refuse::NotRunHere),
            (EnemyState { alive: false, ..p }, Refuse::Dead),
            (EnemyState { dying: true, ..p }, Refuse::Dead),
            (EnemyState { scripted: true, ..p }, Refuse::Scripted),
            (EnemyState { in_throw: true, ..p }, Refuse::InThrow),
            (EnemyState { latched: true, ..p }, Refuse::AlreadyStaggered),
            (EnemyState { reaction_pending: true, ..p }, Refuse::AlreadyStaggered),
            (EnemyState { parried_anim: true, ..p }, Refuse::AlreadyStaggered),
            (EnemyState { parrier_here: false, ..p }, Refuse::ParrierNotHere),
            (EnemyState { parrier_usable: false, ..p }, Refuse::ParrierCopyNotHostile),
            (EnemyState { has_parried_reaction: false, ..p }, Refuse::NoParriedReaction),
            (EnemyState { loading: true, alive: false, in_throw: true, ..p }, Refuse::Loading),
        ];
        for (s, why) in cases {
            assert_eq!(state_check(&s), Err(why), "{s:?}");
            let o = word_outcome(&s);
            assert_eq!(o, Outcome::WouldRefuse(why));
            assert_ne!(o, Outcome::Refused(why));
            assert!(o.words().starts_with("would refuse ("), "{}", o.words());
        }
        assert_eq!(Outcome::would(Ok(())), Outcome::WouldApply);
        assert_ne!(word_outcome(&p), Outcome::Applied);
        // The default (nothing read) refuses at the first check.
        assert_eq!(state_check(&EnemyState::default()), Err(Refuse::NotInSession));
    }

    #[test]
    fn claim_lines_cap_per_second_and_per_scope_with_one_cap_line() {
        let mut b = LineBudget::new(CLAIM_LINES_PER_SECOND, CLAIM_LINES_MAX);
        // Four a second.
        let steps: Vec<EventStep> = (0..6).map(|_| b.take(1_000)).collect();
        assert_eq!(steps.iter().filter(|s| **s == EventStep::Write).count(), 4);
        assert_eq!(steps[4], EventStep::Quiet);
        // 300 a scope, then one cap line, then nothing.
        let mut written = 4;
        let mut caps = 0;
        for i in 0..2_000u64 {
            match b.take(2_000 + i * 1_000) {
                EventStep::Write => written += 1,
                EventStep::Cap => caps += 1,
                EventStep::Quiet | EventStep::FightCap { .. } => {}
            }
        }
        assert_eq!((written, caps), (CLAIM_LINES_MAX, 1));
        assert!(!b.session_full());
        // A new scope (a fight, a load) starts again; ten scopes' worth in a session, then one cap line for good.
        let mut total = written;
        let mut session_caps = 0;
        let mut t = 10_000_000u64;
        for _ in 0..12 {
            b.new_scope();
            for _ in 0..400 {
                t += 1_000;
                match b.take(t) {
                    EventStep::Write => total += 1,
                    EventStep::Cap if b.session_full() => session_caps += 1,
                    _ => {}
                }
            }
        }
        assert_eq!(total, CLAIM_LINES_MAX * 10);
        assert_eq!(session_caps, 1);
    }

    #[test]
    fn only_the_main_players_parry_of_a_copy_is_claimed_and_carried_by_one_peer() {
        assert!(claimable(true, true, false, Some(false)));
        // An enemy this game runs, a player, nobody, an unknown owner, or a parry by anyone but the main player.
        assert!(!claimable(true, true, false, Some(true)));
        assert!(!claimable(true, true, true, Some(false)));
        assert!(!claimable(true, false, false, Some(false)));
        assert!(!claimable(true, true, false, None));
        assert!(!claimable(false, true, false, Some(false)));
        assert_eq!(carrier(Some(1), Some(2)), (Carrier::Fast, Some(1)));
        assert_eq!(carrier(None, Some(2)), (Carrier::Word, Some(2)));
        assert_eq!(carrier(None, None), (Carrier::Nobody, None));
    }

    #[test]
    fn the_own_parry_and_the_ripostes_stagger_are_numbers_against_t() {
        assert_eq!(nearest_own_parry(&[], 1_000), None);
        assert_eq!(nearest_own_parry(&[100, 950, 1_200], 1_000), Some(950));
        // Only within two seconds of T: an older parry of the same enemy was another swing.
        assert_eq!(nearest_own_parry(&[10_000], 70_000), None);
        assert_eq!(nearest_own_parry(&[10_000, 68_500], 70_000), Some(68_500));
        assert_eq!(own_parry_words(None, 1_000), "none");
        assert_eq!(own_parry_words(Some(950), 1_000), "at 950 ms (50 ms before T)");
        assert_eq!(own_parry_words(Some(1_030), 1_000), "at 1030 ms (30 ms after T)");
        // The copy's stagger (anim 8000) started 16 ms after the parry at 10_000, and again at 10_160 (the owner's start
        // arriving): pressed at 10_700, it is 540 ms in and was restarted.
        let starts = [(3030, 9_400), (8000, 10_016), (8000, 10_160), (3040, 11_500)];
        assert_eq!(stagger_age(&starts, 10_000, 10_700), Some((540, true)));
        assert_eq!(stagger_age(&starts, 10_000, 10_100), Some((84, false)));
        // Nothing started after the parry: no stagger.
        assert_eq!(stagger_age(&starts[..1], 10_000, 10_700), None);
        assert_eq!(stagger_lead(540, 400), 140);
        assert_eq!(stagger_lead(300, 400), -100);
    }

    #[test]
    fn own_parries_are_kept_two_seconds_per_enemy_and_the_cap_counts_only_recent_enemies() {
        let mut own = OwnParries::default();
        // (a) Parried at 10 s; a claim at 70 s that this game did not parry finds none.
        own.add(0x10, 10_000);
        assert_eq!(own.nearest(0x10, 10_100), Some(10_000));
        own.forget(70_000);
        assert_eq!(own.nearest(0x10, 70_000), None);
        assert_eq!(own.enemies(), 0);
        // Even unforgotten, a parry two seconds or more from T is not this swing's.
        own.add(0x10, 10_000);
        assert_eq!(own.nearest(0x10, 12_500), None);
        // (b) 40 enemies parried over a long session: the cap holds only the ones parried in the last two seconds, so a
        // new enemy's parry is kept.
        let mut own = OwnParries::default();
        for i in 0..40u64 {
            own.add(0x100 + i, i * 5_000);
        }
        assert!(own.enemies() <= 1, "{}", own.enemies());
        own.add(0x999, 200_100);
        assert_eq!(own.nearest(0x999, 200_150), Some(200_100));
        // Within two seconds the enemy cap still holds (32), and each enemy keeps its last 8.
        let mut own = OwnParries::default();
        for i in 0..40u64 {
            own.add(0x100 + i, 300_000 + i);
        }
        assert_eq!(own.enemies(), 32);
        assert_eq!(own.nearest(0x100 + 39, 300_039), None);
        for i in 0..10u64 {
            own.add(0x100, 300_100 + i * 10);
        }
        assert_eq!(own.by_enemy.get(&0x100).map(|o| o.len()), Some(8));
        // A shared clock that jumped back strands nothing in its future.
        own.forget(100_000);
        assert_eq!(own.enemies(), 0);
        own.clear();
    }

    // Plan 2026-12-08/05: one parry verdict.

    fn gate() -> SoleGate {
        SoleGate {
            at_parry_block: true,
            at_force_parry_block: false,
            force_switch_on: true,
            parrier_copy: true,
            peer_sole: true,
            parried_enemy_here: true,
            switch_on: true,
            tripped: false,
        }
    }

    /// Spec 2026-12-09/04: the force-parry block's return is a sole site (the parry block's stays one); any other caller
    /// of slot 9 is not.
    #[test]
    fn the_force_parry_return_is_a_sole_site() {
        const SITES: [usize; 2] = [0x44_b53b, 0x44_b2e8];
        assert_eq!(sole_return_site(0x44_b53b, &SITES), Some(SoleSite::Parry));
        assert_eq!(sole_return_site(0x44_b2e8, &SITES), Some(SoleSite::ForceParry));
        assert_eq!(sole_return_site(0x44_b2e9, &SITES), None);
        assert_eq!(sole_return_site(0, &SITES), None);
        let force = SoleGate { at_parry_block: false, at_force_parry_block: true, ..gate() };
        assert!(suppress(force), "a sole copy's force parry is left to its game");
        assert!(!suppress(SoleGate { force_switch_on: false, ..force }), "force_parry_sole off: build 25");
        assert!(suppress(SoleGate { force_switch_on: false, ..gate() }), "the parry block does not need force_parry_sole");
        assert!(!suppress(SoleGate { switch_on: false, ..force }), "parry_claims off: vanilla");
        assert!(!suppress(SoleGate { tripped: true, ..force }));
    }

    /// Spec 2026-12-09/04: a defender that is not a sole partner's copy keeps the vanilla force parry (and parry).
    #[test]
    fn a_non_sole_defender_keeps_vanilla() {
        let force = SoleGate { at_parry_block: false, at_force_parry_block: true, ..gate() };
        for g in [
            SoleGate { parrier_copy: false, ..force },
            SoleGate { peer_sole: false, ..force },
            SoleGate { parried_enemy_here: false, ..force },
            SoleGate { at_force_parry_block: false, ..force },
        ] {
            assert!(!suppress(g), "{g:?}");
        }
    }

    /// Spec 2026-12-09/04: the force line waits for the same peer's claim on the same enemy, up to 1500 ms.
    #[test]
    fn a_left_force_parry_waits_for_its_claim() {
        const P: u64 = 7;
        const E: u64 = 0x10;
        assert_eq!(force_claim(10_000, P, E, &[], 10_100), ForceClaim::Waiting);
        assert_eq!(force_claim(10_000, P, E, &[], 11_501), ForceClaim::None);
        assert_eq!(force_claim(10_000, P, E, &[(P, E, 10_240)], 10_300), ForceClaim::Arrived(240));
        assert_eq!(force_claim(10_000, P, E, &[(P, E, 9_700)], 10_000), ForceClaim::Arrived(0), "the claim came first");
        assert_eq!(force_claim(10_000, P, E, &[(P, E, 9_400), (8, E, 10_100), (P, 0x11, 10_100)], 11_600), ForceClaim::None);
        assert_eq!(force_claim_words(ForceClaim::Arrived(240)), "claim arrived 240 ms later");
        assert_eq!(force_claim_words(ForceClaim::None), "claim none in 1500 ms");
    }

    /// Decision 1: the slot-9 hook returns "no parry" only at the parry block (never the force-parry block), for a
    /// partner's copy whose game offers `PARRY_SOLE` in a fresh hello while this game offers it too, on an enemy this game
    /// runs, with the switch on and the breaker not tripped; anything else calls the game.
    #[test]
    fn suppress_only_for_a_fresh_sole_peer_at_the_parry_block() {
        assert!(suppress(gate()));
        for g in [
            SoleGate { at_parry_block: false, ..gate() },
            SoleGate { parrier_copy: false, ..gate() },
            SoleGate { peer_sole: false, ..gate() },
            SoleGate { parried_enemy_here: false, ..gate() },
            SoleGate { switch_on: false, ..gate() },
            SoleGate { tripped: true, ..gate() },
        ] {
            assert!(!suppress(g), "{g:?}");
        }
        // The peer's side comes from its hello: fresh and offering the bit, with this game offering it.
        let mut h = Hellos::default();
        h.heard(A, caps::ALL, 0);
        let peer_sole = |own: u8, now: u64, h: &Hellos| pair(caps::PARRY_SOLE, own, A, h, now);
        assert!(suppress(SoleGate { peer_sole: peer_sole(caps::ALL, 1_000, &h), ..gate() }));
        assert!(!suppress(SoleGate { peer_sole: peer_sole(caps::ALL, 1 + HELLO_FRESH_MS, &h), ..gate() }), "stale hello");
        assert!(!suppress(SoleGate { peer_sole: peer_sole(caps::ALL & !caps::PARRY_SOLE, 1_000, &h), ..gate() }), "own off");
        assert!(!suppress(SoleGate { peer_sole: peer_sole(caps::ALL, 1_000, &Hellos::default()), ..gate() }), "unheard");
    }

    /// Mixed builds: a build 24 game's hello never carries 16 (its masks are at most 15), so the pair stays off and the
    /// copy-parries stay vanilla; and build 24's `caps::ALL` (15) drops 16 from this build's hello.
    #[test]
    fn a_build24_hello_keeps_vanilla() {
        const BUILD24_ALL: u8 = 15;
        let mut h = Hellos::default();
        h.heard(A, parse_hello(&hello_text(BUILD24_ALL)).unwrap_or(0), 0);
        assert_eq!(pair_why(caps::PARRY_SOLE, caps::ALL, A, &h, 1), Pair::PeerLacks);
        assert!(!suppress(SoleGate { peer_sole: pair(caps::PARRY_SOLE, caps::ALL, A, &h, 1), ..gate() }));
        // This build's own hello, read by build 24's parse (mask & 15): the bit is gone, every other bit kept.
        assert_eq!(parse_hello(&hello_text(caps::ALL)), Some(caps::ALL));
        // Build 25 merge: spec 04's INTRO_WALKER (32) is dropped by build 24's parse too.
        assert_eq!(caps::ALL & BUILD24_ALL, caps::ALL & !caps::PARRY_SOLE & !caps::INTRO_WALKER & !caps::PARRY_REACTION);
        // Build 24's answer codes are never sent to it: the would path keeps the old checks (no new reason).
        assert!(Refuse::ALL[..13].iter().all(|r| !matches!(r, Refuse::AlreadyParried | Refuse::ApplyLate | Refuse::ApplyUnsafe)));
        assert_eq!((Refuse::AlreadyParried.code(), Refuse::ApplyLate.code(), Refuse::ApplyUnsafe.code()), (13, 14, 15));
        let mut s = EnemyState::passing();
        s.scripted = true;
        assert_eq!(word_outcome(&s), Outcome::WouldRefuse(Refuse::Scripted));
    }

    /// Decision 4's "already parried": the window starts at the record's last rising edge of bit 10 at or before T; a
    /// mark at or after it (by anyone, our applies too) refuses, a mark of the previous swing does not.
    #[test]
    fn already_parried_by_the_bit10_window() {
        let mut ring = Ring::default();
        // Swing 1 (parryable 300-400 ms in, from 1_000), swing 2 from 2_000.
        play(&mut ring, 3000, 1_000, 900);
        play(&mut ring, 3001, 2_000, 900);
        // T inside swing 2's window (its rise at 2_304: the first 16 ms entry at or after 300 ms in).
        let t = 2_350;
        let edge = ring.parry_window_start(t);
        assert_eq!(edge, Some(2_304));
        let from = window_from(edge, t);
        assert!(!already_parried(&[1_310], from, 2_400), "a mark on swing 1");
        assert!(already_parried(&[1_310, 2_330], from, 2_400), "a mark in this window");
        assert!(already_parried(&[2_304], from, 2_400), "at the edge");
        assert!(!already_parried(&[2_500], from, 2_400), "not after now");
        // T before swing 2's rise: swing 1's window is the one named.
        assert_eq!(ring.parry_window_start(2_200), Some(1_304));
        // No edge in the record: T minus the fallback.
        assert_eq!(Ring::default().parry_window_start(t), None);
        assert_eq!(window_from(None, t), t - WINDOW_FALLBACK_MS);
        // The sole check names it after the state checks and before scripted.
        assert_eq!(sole_check(&EnemyState::passing(), true, true), Err(Refuse::AlreadyParried));
        assert_eq!(sole_check(&EnemyState { alive: false, ..EnemyState::passing() }, true, true), Err(Refuse::Dead));
        assert_eq!(sole_check(&EnemyState::passing(), false, false), Ok(()));
    }

    /// Decision 4's "scripted" is about the play, never a time window: a cutscene, or a current base-layer play that is
    /// neither the claimed play nor one ever parryable on this enemy; overlays are left out of the base layer.
    #[test]
    fn scripted_by_play_not_time() {
        let ever = |a: i32| [3000, 3001].contains(&a);
        // The claimed play, however long after T.
        assert!(!scripted(false, Some(3000), 3000, ever));
        // A combo's next swing that was parryable before.
        assert!(!scripted(false, Some(3001), 3000, ever));
        // A transition never parryable: scripted, at once.
        assert!(scripted(false, Some(20_000), 3000, ever));
        // A cutscene: scripted whatever the play.
        assert!(scripted(true, Some(3000), 3000, ever));
        // An unknown play: not scripted.
        assert!(!scripted(false, None, 3000, ever));
        // The base layer skips a learned overlay: the hit flinch over the claimed attack is not the play.
        let mut ring = Ring::default();
        play(&mut ring, 3000, 1_000, 200);
        ring.push(Entry { at_ms: 1_216, anim: 2_009_000, into_ms: 0, parryable: false, latched: false, throw: 0 });
        let overlay = |a: i32| a == 2_009_000;
        assert_eq!(ring.newest_play(overlay), Some(3000));
        assert_eq!(ring.newest_play(|_| false), Some(2_009_000));
        assert!(!scripted(false, ring.newest_play(overlay), 3000, ever));
        assert!(scripted(false, ring.newest_play(|_| false), 3000, ever));
        // The sole check refuses it last.
        assert_eq!(sole_check(&EnemyState::passing(), false, true), Err(Refuse::Scripted));
        assert_eq!(sole_check(&EnemyState { scripted: true, ..EnemyState::passing() }, false, false), Ok(()), "state's own flag is the rule's");
    }

    /// R3's fallback: a play that starts within 80 ms after a hit on that enemy type, 3 times of 3, is an overlay; one
    /// start without a hit keeps it a play for good.
    #[test]
    fn overlays_are_learned_from_three_starts_after_a_hit() {
        let mut o = Overlays::default();
        assert!(!o.start(4100, 2_009_000, 1_040, Some(1_000)));
        assert!(!o.start(4100, 2_009_000, 2_060, Some(2_000)));
        assert!(o.start(4100, 2_009_000, 3_010, Some(3_000)), "learned on the third");
        assert!(o.is_overlay(4100, 2_009_000));
        assert!(!o.start(4100, 2_009_000, 4_000, Some(4_000)), "said once");
        assert!(!o.is_overlay(4101, 2_009_000), "by enemy type");
        // An attack that once started with no hit before it is never an overlay.
        assert!(!o.start(4100, 3000, 1_000, None));
        assert!(!o.start(4100, 3000, 2_000, Some(1_990)));
        assert!(!o.start(4100, 3000, 3_000, Some(2_995)));
        assert!(!o.start(4100, 3000, 4_000, Some(3_995)));
        assert!(!o.is_overlay(4100, 3000));
        // A start 80+ ms after the hit is not "after a hit".
        let mut o = Overlays::default();
        for i in 0..3u64 {
            o.start(7, 9, 1_000 * i + 200, Some(1_000 * i));
        }
        assert!(!o.is_overlay(7, 9));
    }

    /// Decision 4's throw refusal reads the throw node, both roles and both death throws; never a flag bit.
    #[test]
    fn throw_refused_by_the_node() {
        for state in [3u8, 4, 5, 6] {
            assert!(in_throw(state), "{state}");
            let s = EnemyState { in_throw: in_throw(state), ..EnemyState::passing() };
            assert_eq!(sole_check(&s, false, false), Err(Refuse::InThrow));
        }
        for state in [0u8, 1, 2, 7, 255] {
            assert!(!in_throw(state), "{state}");
        }
        // A throw comes before the parry window and the play.
        assert_eq!(sole_check(&EnemyState { in_throw: true, ..EnemyState::passing() }, true, true), Err(Refuse::InThrow));
    }

    /// Decision 6: two applies in a row with no new play within 10 frames trip the breaker, once; a reaction between
    /// them resets the count; a parry mark inside a stagger this game applied trips it at once.
    #[test]
    fn breaker_after_two_applies_with_no_reaction() {
        let mut b = Breaker::default();
        assert_eq!(b.applied(false), None);
        assert_eq!(b.applied(true), None, "a reaction resets");
        assert_eq!(b.applied(false), None);
        assert_eq!(b.tripped(), None);
        assert_eq!(b.applied(false), Some(Trip::NoReaction));
        assert_eq!(b.tripped(), Some(Trip::NoReaction));
        assert_eq!(b.applied(false), None, "the warn line once");
        assert_eq!(b.mark_in_stagger(), None);
        let mut b = Breaker::default();
        assert_eq!(b.mark_in_stagger(), Some(Trip::MarkInStagger));
        assert_eq!(b.applied(false), None);
        assert_eq!(b.tripped(), Some(Trip::MarkInStagger));
        assert!(Trip::NoReaction.words().contains("10 frames"));
    }

    /// A claim word is applied once per (peer, boot, seq) within 10 s: a side-channel resend, or the same seq from
    /// another peer or another boot, is told apart.
    #[test]
    fn dedup_by_peer_boot_seq() {
        let mut s = SeenClaims::default();
        assert!(s.first(A, 9, 1, 0));
        assert!(!s.first(A, 9, 1, 5_000), "a resend");
        assert!(s.first(B, 9, 1, 5_000), "another peer");
        assert!(s.first(A, 10, 1, 5_000), "a restarted game");
        assert!(s.first(A, 9, 2, 5_000), "the next claim");
        assert!(s.first(A, 9, 1, 5_001 + SOLE_SEEN_MS), "forgotten after 10 s");
        s.clear();
        assert!(s.first(B, 9, 1, 0));
        // The cap drops the oldest.
        let mut s = SeenClaims::default();
        for seq in 0..300u32 {
            assert!(s.first(A, 1, seq, 1));
        }
        assert!(s.first(A, 1, 0, 1), "the oldest went at the cap");
        assert!(!s.first(A, 1, 299, 1));
    }

    #[test]
    fn carrier_delays_are_min_median_and_max() {
        let mut d = Delays::default();
        assert_eq!(d.take(), None);
        for ms in [120, 95, 300, 101] {
            d.add(ms);
        }
        assert_eq!(d.take(), Some((95, 120, 300, 4)));
        assert_eq!(d.take(), None);
    }

    /// Review of plan 2026-12-08/05: a claim held through a stall is a plain miss; only the shared clock can tell.
    #[test]
    fn a_claim_older_than_a_second_is_late() {
        assert!(!claim_too_old(10_290, 10_000, true), "the measured carrier");
        assert!(!claim_too_old(11_000, 10_000, true));
        assert!(claim_too_old(11_001, 10_000, true));
        assert!(claim_too_old(14_000, 10_000, true), "a word held through a link repair");
        assert!(!claim_too_old(14_000, 10_000, false), "two own clocks are not compared");
        assert!(!claim_too_old(9_950, 10_000, true), "stamped after its arrival: the clock's error");
    }

    /// Review of plan 2026-12-08/05: a silent side channel ends the suppression within three heartbeats.
    #[test]
    fn the_suppression_needs_a_live_side_channel() {
        assert!(sole_link_live(true, Some(0)));
        assert!(sole_link_live(true, Some(LINK_FRESH_MS)));
        assert!(!sole_link_live(true, Some(LINK_FRESH_MS + 1)));
        assert!(!sole_link_live(true, None), "never heard");
        assert!(!sole_link_live(false, Some(0)), "lost or ended");
    }

    /// Review of plan 2026-12-08/05: the parried reaction a mark (our apply's or a vanilla parry's) starts is never a
    /// start "after a hit", so the learner cannot take a stagger for a flinch overlay.
    #[test]
    fn a_play_right_after_a_parry_mark_is_its_reaction() {
        assert!(parry_near_start(&[1_000], 1_016));
        assert!(parry_near_start(&[1_000], 1_000 + PARRY_START_NEAR_MS));
        assert!(!parry_near_start(&[1_000], 1_001 + PARRY_START_NEAR_MS));
        assert!(parry_near_start(&[1_030], 1_000), "the same frame on two clocks");
        assert!(!parry_near_start(&[1_100], 1_000), "a later mark");
        assert!(!parry_near_start(&[], 1_000));
        // Three sole applies, each staggering 16-33 ms later: learned as an overlay when fed as hits, never when the
        // marks keep them out (what claim_watch's record passes for such a start).
        let mut fed = Overlays::default();
        let mut kept = Overlays::default();
        let mut learned = false;
        for (i, apply) in [1_000u64, 5_000, 9_000].into_iter().enumerate() {
            let start = apply + 16 + 8 * i as u64;
            learned |= fed.start(4100, 2_020_015, start, Some(apply));
            let hit = (!parry_near_start(&[apply], start)).then_some(apply);
            assert!(!kept.start(4100, 2_020_015, start, hit));
        }
        assert!(learned && fed.is_overlay(4100, 2_020_015), "the bug the review found");
        assert!(!kept.is_overlay(4100, 2_020_015));
    }

    #[test]
    fn record_misses_are_counted_per_scope_and_summed_in_one_line() {
        let mut c = RecordCounts::default();
        assert_eq!(c.summary("load"), None);
        c.walk(0);
        c.walk(5);
        c.walk(2);
        assert_eq!(c.summary("fight"), None);
        c.claim(true, true);
        c.claim(false, true);
        c.claim(true, false);
        c.claim(false, false);
        c.claim(false, false);
        assert_eq!((c.claims, c.lead_known, c.unknown_in_record, c.not_in_record, c.most_past_cap), (5, 2, 1, 2, 5));
        assert_eq!(
            c.summary("fight").as_deref(),
            Some(
                "combat: claim record this fight: 5 claims received; lead known 2, lead unknown with the enemy in the record 1, not in the record 2; most enemies near past the 16 in one walk 5"
            )
        );
        // Spec 2026-12-09/04: force parries left to a partner join the line (and make one alone).
        c.force(2, 1);
        assert!(c.summary("fight").is_some_and(|l| l.ends_with("; force parries left to a partner 2 (a claim followed 1)")));
        let mut f = RecordCounts::default();
        f.force(1, 0);
        assert!(f.summary("load").is_some_and(|l| l.contains("0 claims received") && l.ends_with("partner 1 (a claim followed 0)")));
    }

    /// docs/plans/2026-12-09/05 decision 1 (PORT item 162): the other player's hit on a thrown enemy goes past the
    /// may-hit's invincibility test; anything else keeps the game's answer.
    #[test]
    fn a_non_thrower_hits_a_thrown_enemy() {
        let hit = ThrownHit { gate_on: true, switch_on: true, normal_hit: true, attacker_player: true, throw: 4, ..ThrownHit::default() };
        assert!(thrown_hit_allowed(hit));
        assert!(thrown_hit_allowed(ThrownHit { throw: 6, ..hit }), "a death throw");
        assert!(!thrown_hit_allowed(ThrownHit { throw: 0, ..hit }), "not thrown: the game's answer (the apply's gate keeps the window)");
        assert!(!thrown_hit_allowed(ThrownHit { throw: 3, ..hit }), "the thrower itself");
        assert!(!thrown_hit_allowed(ThrownHit { gate_on: false, ..hit }), "solo or crit co-op off");
        assert!(!thrown_hit_allowed(ThrownHit { switch_on: false, ..hit }), "crit_thrown_hits off: build 25");
        assert!(!thrown_hit_allowed(ThrownHit { normal_hit: false, ..hit }), "the parry, force-parry and bullet calls");
        assert!(!thrown_hit_allowed(ThrownHit { attacker_player: false, ..hit }), "an enemy's hit");
        assert!(!thrown_hit_allowed(ThrownHit { victim_player: true, ..hit }));
        assert!(!thrown_hit_allowed(ThrownHit { victim_friendly: true, ..hit }));
        // The probe's exits, in the game's order.
        assert_eq!(hit_exit(8, 3, 0, 1, 0, 0), HitExit::Debug);
        assert_eq!(hit_exit(0, 3, 0, 1, 0, 0), HitExit::Kind3);
        assert_eq!(hit_exit(0, 0, 0x40, 1, 0, 0), HitExit::Parry);
        assert_eq!(hit_exit(0, 0, 0, 0x21, 0x10, 1), HitExit::Invincible(0));
        assert_eq!(hit_exit(0, 0, 0, 0x22, 0x10, 1), HitExit::ChrFlag);
        assert_eq!(hit_exit(0, 0, 0, 0x22, 0, 1), HitExit::Invincible(1));
        assert_eq!(hit_exit(0, 0, 0, 0x30, 0, 1), HitExit::Invincible(5));
        assert_eq!(hit_exit(0, 0, 0, 0x18, 0, 1), HitExit::Invincible(4), "bit 3 (the crit flag) is not read by the hit test");
        assert_eq!(hit_exit(0, 0, 0, 0x8, 0, 1), HitExit::Flag210);
        assert_eq!(hit_exit(0, 0, 0, 0x8, 0, 0), HitExit::None);
        let all = [HitExit::Debug, HitExit::Kind3, HitExit::Parry, HitExit::Invincible(0), HitExit::Invincible(1), HitExit::Invincible(5), HitExit::Invincible(4), HitExit::ChrFlag, HitExit::Flag210, HitExit::None];
        for (i, e) in all.iter().enumerate() {
            assert_eq!(e.index(), i);
            assert_ne!(HitExit::words_at(i), "?");
        }
        assert_eq!(HitExit::COUNT, all.len());
    }

    /// Decision 2: the thrower's own hits stay vanilla, also when this game reads the thrower as a player copy whose
    /// handle does not match the enemy's `counter_party` (the copy view: a player whose throw node says thrower).
    #[test]
    fn the_thrower_copy_stays_vanilla() {
        let hit = ThrownHit { gate_on: true, switch_on: true, normal_hit: true, attacker_player: true, throw: 4, ..ThrownHit::default() };
        assert!(!thrown_hit_allowed(ThrownHit { by_thrower: true, ..hit }));
        assert!(thrown_hit_allowed(ThrownHit { by_thrower: false, ..hit }));
    }

    /// Decision 3: the window is the thrown phase plus while bit 3 stays up after it; no fixed tail, and a bit 3 seen
    /// with no throw before it opens nothing. Decision 4: an opened hit takes no stance with `crit_stance_kept`.
    #[test]
    fn the_window_closes_with_bit_3() {
        assert!(crit_window_open(4, false, false), "thrown");
        assert!(crit_window_open(6, true, false), "a death throw");
        assert!(crit_window_open(0, true, true), "the get-up with bit 3 up");
        assert!(!crit_window_open(0, false, true), "bit 3 down: closed");
        assert!(!crit_window_open(0, true, false), "bit 3 with no throw before it");
        // A get-up: open while bit 3 lasts, then closed for good.
        let mut open = false;
        let frames = [(4, true), (4, true), (0, true), (0, true), (0, false), (0, true)];
        let seen: Vec<bool> = frames
            .iter()
            .map(|&(n, b)| {
                open = crit_window_open(n, b, open);
                open
            })
            .collect();
        assert_eq!(seen, vec![true, true, true, true, false, false]);
        assert_eq!(opened_stance(12.5, true), 0.0);
        assert_eq!(opened_stance(12.5, false), 12.5);
        assert_eq!(opened_stance(-1.0, false), 0.0);
    }

    /// docs/plans/2026-12-09b/08 decision 1: an opened hit on a thrown enemy (4, or 6 in a death throw) keeps the
    /// release byte at 0.
    #[test]
    fn an_opened_hit_keeps_the_throw() {
        assert!(release_byte_kept(true, true, 4));
        assert!(release_byte_kept(true, true, 6));
    }

    /// The thrower's own hits (never opened) and a hit outside the thrown states (the get-up, a closed window) keep the
    /// game's byte.
    #[test]
    fn the_thrower_and_closed_windows_are_vanilla() {
        assert!(!release_byte_kept(true, false, 4), "the thrower's own riposte hit");
        for state in [0, 1, 2, 3, 5] {
            assert!(!release_byte_kept(true, true, state), "state {state}");
        }
    }

    /// Off: build 26 (an opened hit may release the throw).
    #[test]
    fn switch_off_is_build_26() {
        assert!(!release_byte_kept(false, true, 4));
        assert!(!release_byte_kept(false, true, 6));
    }
}
