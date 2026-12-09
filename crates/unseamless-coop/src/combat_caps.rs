//! Fork (2026-12-07, docs/plans/2026-12-07/02-combat-capabilities.md): each game says what it can do in combat.
//!
//! Each game in a session sends a "combat hello" over the side channel (progress kind [`KIND_COMBAT_HELLO`]): a mask of
//! what its own switches and installed hooks allow (`unseamless_core::combat::caps`): fast enemy sync (spec 03), the
//! enemy chase floor (03), claim logging (04), parry claims (05). Each game decides from the hellos it hears, with no
//! rows, no mode word and no toasts:
//! - fast enemy sync runs only while every other player of the session roster (the session manager's list, as
//!   `net_watch` reads it) has a fresh hello offering it and this game offers it too ([`fast_enemy_ok`], README D2);
//! - claims go to one peer whose fresh hello offers them ([`claim_log_peer`], [`parry_apply_peer`]; per pair, README
//!   D1).
//!
//! The hello goes out at the session's start, every 10 s while a member is unheard, every 60 s after, every 5 minutes to
//! a member that left 3 unanswered (`combat::HelloClock`; a hello counts against a member only while its game is in the
//! world as this game sees it, `in_world`, and the member is named only after the third hello's answer window); a new
//! or changed hello is answered at once. A game whose mask is 0 sends nothing (exactly build 23); a build 23 peer (no
//! hello) leaves everything off. Nothing here changes a fight by itself: the atomics are read by specs 03-05 on the game
//! thread. Log only otherwise (no player-visible message).
//! Work every 250 ms on the game thread, the roster at most once a second; session end turns everything off at once.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use eldenring::cs::{CSSessionManager, LobbyState};
use unseamless_core::combat::{self, Hellos, HelloClock, NotAll, Offers, Pair, caps};
use unseamless_core::diagnostics::peer_tag;

/// The combat hello's progress kind (README "Shared numbers": 48; build 23's highest is 47, the fix batch uses 51-61).
/// A build 21-23 game logs `unknown progress kind 48` once per message and ignores it.
pub(crate) const KIND_COMBAT_HELLO: u8 = 48;

/// The work runs this often (ms).
const WORK_EVERY_MS: u64 = 250;
/// The roster is read at most this often (ms).
const ROSTER_EVERY_MS: u64 = 1_000;
/// A roster member's copy hidden this long (not drawn, not in the in-area warp fade list) counts as in the world anyway
/// (ms): a copy the game left invisible (show_players' case) must not keep an older build's game at the 10 s resend for
/// good.
const HIDDEN_IN_WORLD_MS: u64 = 60_000;
/// This module's lines per session (each line is written on a change only; a safety cap for a flapping link).
const LINES_MAX: u32 = 400;
static LINES: AtomicU32 = AtomicU32::new(0);

/// Every game offers `FAST_ENEMY` (spec 03 reads it every frame).
static FAST_OK: AtomicBool = AtomicBool::new(false);
/// The Steam id of the peer that takes claim logging words / parry claims (0 = none).
static CLAIM_LOG_PEER: AtomicU64 = AtomicU64::new(0);
static PARRY_APPLY_PEER: AtomicU64 = AtomicU64::new(0);
/// Plan 2026-12-08/05: every roster member the `PARRY_SOLE` pair holds with (0 = empty), and this game's own offer of it.
const SOLE_MAX: usize = 8;
static SOLE_PEERS: [AtomicU64; SOLE_MAX] = [const { AtomicU64::new(0) }; SOLE_MAX];
static OWN_SOLE: AtomicBool = AtomicBool::new(false);
/// Spec 03 review: the first roster member whose game is not in the world here ([`in_world`]; 0 = none), and the roster
/// itself, as of the last roster read (spec 03's load pause reads them every frame).
static NOT_HERE: AtomicU64 = AtomicU64::new(0);
static ROSTER_NOW: Mutex<Vec<u64>> = Mutex::new(Vec::new());

/// Whether fast enemy sync may run now: every game of the session, this one included, offers it in a fresh hello.
pub(crate) fn fast_enemy_ok() -> bool {
    FAST_OK.load(Ordering::Relaxed)
}

/// The first roster member whose game is not in the world as this game sees it (a join load, or a copy gone and not yet
/// drawn again), as of the last roster read: spec 03 pauses fast enemy sync for it (spec 03 review: a join load sends
/// no load word).
pub(crate) fn first_not_here() -> Option<u64> {
    Some(NOT_HERE.load(Ordering::Relaxed)).filter(|&id| id != 0)
}

/// The other players of the session roster as of the last read in the world (empty out of a session; None while the
/// snapshot is being written).
pub(crate) fn roster_now() -> Option<Vec<u64>> {
    ROSTER_NOW.try_lock().ok().map(|r| r.clone())
}

/// The mask of `id`'s fresh hello (0 when unheard, stale or the state busy; spec 2026-12-08/04 decision 12).
pub(crate) fn peer_caps(id: u64) -> u8 {
    let now = crate::net_watch::mono_ms();
    STATE.try_lock().ok().and_then(|g| g.as_ref().and_then(|st| st.hellos.fresh(id, now))).unwrap_or(0)
}

/// Whether every other player of the roster has a fresh hello offering `bit` (a broadcast word only those games read;
/// false with nobody else, an unheard member or the state busy).
pub(crate) fn every_peer_offers(bit: u8) -> bool {
    let now = crate::net_watch::mono_ms();
    STATE.try_lock().ok().is_some_and(|g| {
        g.as_ref().is_some_and(|st| !st.roster.is_empty() && st.roster.iter().all(|id| st.hellos.fresh(*id, now).is_some_and(|m| m & bit != 0)))
    })
}

/// The peer whose fresh hello offers claim logging, while this game offers it too.
pub(crate) fn claim_log_peer() -> Option<u64> {
    Some(CLAIM_LOG_PEER.load(Ordering::Relaxed)).filter(|&id| id != 0)
}

/// The peer whose fresh hello offers parry claims, while this game offers them too.
pub(crate) fn parry_apply_peer() -> Option<u64> {
    Some(PARRY_APPLY_PEER.load(Ordering::Relaxed)).filter(|&id| id != 0)
}

/// Plan 2026-12-08/05: whether one parry verdict holds with `peer` (its fresh hello offers `PARRY_SOLE` and so does this
/// game), as of the last work (every 250 ms; any thread).
pub(crate) fn sole_with(peer: u64) -> bool {
    peer != 0 && SOLE_PEERS.iter().any(|p| p.load(Ordering::Relaxed) == peer)
}

/// Whether one parry verdict holds with any peer.
pub(crate) fn any_sole() -> bool {
    SOLE_PEERS.iter().any(|p| p.load(Ordering::Relaxed) != 0)
}

/// Whether this game's own mask offers `PARRY_SOLE` (as of the last work).
pub(crate) fn own_offers_sole() -> bool {
    OWN_SOLE.load(Ordering::Relaxed)
}

fn store_sole(peers: &[u64]) {
    for (i, slot) in SOLE_PEERS.iter().enumerate() {
        slot.store(peers.get(i).copied().unwrap_or(0), Ordering::Relaxed);
    }
}

/// What this game can offer now, from its own switches and installed hooks. Each later spec of the combat batch fills
/// in its own fields (03: `fast_enemy_sync`, `timer_hook`, `enemy_floor`; 04: `claim_watch`; 01: `hit_hook`; 05:
/// `parry_claims`, `claim_receiver`, `apply_point`, `apply_refused`). With no hook installed the mask is 0 and no hello
/// is sent. Spec 03 (research 4): enemy copies take 60 records a second smoothly only through the floor, so
/// `smooth_without_floor` stays false.
fn offers() -> Offers {
    Offers {
        fast_enemy_sync: crate::solo_rules::live_fast_enemy_sync(),
        timer_hook: crate::enemy_sync::hooked(),
        enemy_floor: crate::solo_rules::live_smooth_enemy() && crate::partner_motion::enemy_floor_hooked(),
        // Spec 04: claim logging needs spec 01's hit hook too (wired at the build 24 merge: the hooks in and
        // `combat_watch` on, as its tick hands the parries and hits on).
        claim_watch: crate::solo_rules::live_parry_claim_watch(),
        hit_hook: crate::combat_watch::hooked() && crate::solo_rules::live_combat_watch(),
        // Spec 2026-12-08/04 decision 12: the intro by its walker needs the bank-2002 hook.
        intro_walker: crate::solo_rules::live_intro_by_walker() && crate::boss_intro::hooked(),
        // Plan 2026-12-08/05: one parry verdict (the switch, parry_sole's two hooks, the breaker).
        parry_claims: crate::solo_rules::live_parry_claims(),
        sole_hook: crate::parry_sole::hooked(),
        sole_apply: crate::parry_sole::apply_hooked(),
        sole_tripped: crate::parry_sole::tripped(),
        // docs/plans/2026-12-09b/05: the owner uses a claim2 word's reaction.
        parry_reaction: crate::solo_rules::live_parry_two_requests(),
        ..Offers::default()
    }
}

/// The fast enemy sync words of the last decision ("on (every game can)" or "off (...)"; spec 03's line names the
/// reason with them).
static FAST_WORDS: Mutex<String> = Mutex::new(String::new());

/// The last fast enemy sync words (game thread; "off (not decided yet)" before the first decision).
pub(crate) fn fast_words() -> String {
    FAST_WORDS
        .try_lock()
        .ok()
        .map(|w| w.clone())
        .filter(|w| !w.is_empty())
        .unwrap_or_else(|| "off (not decided yet)".to_string())
}

/// The session as this module sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// Out of the lobby, or in the world with nobody else in the roster: everything off and forgotten.
    Over,
    /// In the lobby but not in the world (a load inside the session): everything kept, the roster not read.
    Load,
    /// In the world with another player in the roster.
    Live,
}

/// The phase (pure), as build 22's B3 events read the session: the roster is trusted only in the world (protocol 6).
fn phase(lobby: bool, world: bool, others: bool) -> Phase {
    if !lobby || (world && !others) {
        Phase::Over
    } else if !world {
        Phase::Load
    } else {
        Phase::Live
    }
}

/// The roster members whose game is in the world as this game sees it (pure; review finding 2026-12-07): its character
/// is in this game's player set and drawn, or hidden for an in-area warp, or has been here [`HIDDEN_IN_WORLD_MS`]. A
/// co-op copy is created hidden and drawn only by its own game's "in the world" event (show_players' research), so a
/// guest in its join load is not yet in the world on the host and its hellos are not counted as unanswered. `copies` =
/// (Steam id, drawn or fading) of every other player's copy here; `since` keeps when each was first seen (a copy that
/// is gone is dropped).
fn in_world(roster: &[u64], copies: &[(u64, bool)], since: &mut HashMap<u64, u64>, now: u64) -> Vec<u64> {
    since.retain(|id, _| copies.iter().any(|(c, _)| c == id));
    for &(id, _) in copies {
        since.entry(id).or_insert(now);
    }
    roster
        .iter()
        .copied()
        .filter(|m| {
            copies.iter().any(|&(c, shown)| {
                c == *m && (shown || since.get(m).is_some_and(|&t| now.saturating_sub(t) >= HIDDEN_IN_WORLD_MS))
            })
        })
        .collect()
}

/// The members of the `old` roster that are not in the `new` one (pure): their hellos are forgotten, so one that comes
/// back (perhaps on another build) is unheard until it says hello again (spec 03 review).
fn left_roster(old: &[u64], new: &[u64]) -> Vec<u64> {
    old.iter().copied().filter(|m| !new.contains(m)).collect()
}

/// The first roster member that is not in `here` (pure).
fn first_absent(roster: &[u64], here: &[u64]) -> Option<u64> {
    roster.iter().copied().find(|m| !here.contains(m))
}

/// Whether two roster reads hold the same players (pure; the order does not matter).
fn same_roster(a: &[u64], b: &[u64]) -> bool {
    let (mut a, mut b) = (a.to_vec(), b.to_vec());
    a.sort_unstable();
    b.sort_unstable();
    a == b
}

/// The first roster member that a capability holds with (pure): the one peer claims go to.
fn pair_peer(cap: u8, own: u8, roster: &[u64], hellos: &Hellos, now_ms: u64) -> Option<u64> {
    roster.iter().copied().find(|&m| combat::pair(cap, own, m, hellos, now_ms))
}

/// The reason words of the fast enemy sync line (pure; `tag` names a player).
fn fast_text(state: Result<(), NotAll>, tag: impl Fn(u64) -> String) -> String {
    match state {
        Ok(()) => "on (every game can)".to_string(),
        Err(NotAll::OwnOff) => "off (this game cannot)".to_string(),
        Err(NotAll::NoOtherPlayer) => "off (no other player)".to_string(),
        Err(NotAll::Unheard(m)) => format!("off ({} not heard)", tag(m)),
        Err(NotAll::Lacks(m)) => format!("off ({} cannot)", tag(m)),
    }
}

/// The words of a pair line after "with {tag}" (pure).
fn pair_text(why: Pair, tag: &str) -> String {
    match why {
        Pair::Both => "on (both can)".to_string(),
        Pair::OwnOff => "off (this game cannot)".to_string(),
        Pair::PeerLacks => format!("off ({tag} cannot)"),
        Pair::Unheard => "off (not heard)".to_string(),
    }
}

/// The per-pair capabilities with their log names.
const PAIRS: [(u8, &str); 3] =
    [(caps::PARRY_APPLY, "parry claims"), (caps::CLAIM_LOG, "claim logging"), (caps::PARRY_SOLE, "one parry verdict")];

/// Every roster member a capability holds with (pure), at most [`SOLE_MAX`]: one parry verdict is per copy, not one peer.
fn pair_peers(cap: u8, own: u8, roster: &[u64], hellos: &Hellos, now_ms: u64) -> Vec<u64> {
    roster.iter().copied().filter(|&m| combat::pair(cap, own, m, hellos, now_ms)).take(SOLE_MAX).collect()
}


struct State {
    phase: Phase,
    next_work: u64,
    /// The other players of the session roster (Steam ids), as of the last read in the world.
    roster: Vec<u64>,
    roster_read: Option<u64>,
    /// The roster members whose game is in the world as this game sees it ([`in_world`]; read with the roster), and
    /// when each other player's copy was first seen here.
    here: Vec<u64>,
    copy_since: HashMap<u64, u64>,
    hellos: Hellos,
    clock: HelloClock,
    /// This game's own mask as of the last work.
    own: u8,
    /// A non-zero hello went out this session (a later 0 is said once).
    offered: bool,
    /// The last mask sent this session (its line on the first and on a change).
    sent_mask: Option<u8>,
    /// A new or changed hello was heard, or this game's mask changed: send at once.
    answer_now: bool,
    /// The last fast enemy sync line's words, and each pair line's (by capability and peer).
    fast_line: Option<String>,
    pair_lines: HashMap<(u8, u64), String>,
    fight: bool,
}

impl State {
    fn new() -> Self {
        Self {
            phase: Phase::Over,
            next_work: 0,
            roster: Vec::new(),
            roster_read: None,
            here: Vec::new(),
            copy_since: HashMap::new(),
            hellos: Hellos::default(),
            clock: HelloClock::default(),
            own: 0,
            offered: false,
            sent_mask: None,
            answer_now: false,
            fast_line: None,
            pair_lines: HashMap::new(),
            fight: false,
        }
    }
}

/// Game thread only (this module's tick and flag_sync's progress dispatch, never nested).
static STATE: Mutex<Option<State>> = Mutex::new(None);

fn line(text: impl FnOnce() -> String) {
    if crate::door_watch::take_line(&LINES, LINES_MAX, "combat_caps") {
        log::info!("{}", text());
    }
}

/// Game thread (flag_sync's progress dispatch): another game's hello. Kept by its sender's Steam id (the side channel's
/// sender identity, the same id as the session roster's; research 3); a new or changed one is answered at once.
pub(crate) fn on_hello(from: u64, who: &str) {
    let Some(mask) = combat::parse_hello(who) else { return };
    let now = crate::net_watch::mono_ms();
    let Ok(mut g) = STATE.lock() else { return };
    let st = g.get_or_insert_with(State::new);
    st.clock.heard(from);
    if st.hellos.heard(from, mask, now) {
        st.answer_now = true;
        line(|| format!("combat_caps: {} can: {}", peer_tag(from), caps::names(mask)));
    }
}

/// The session now: (in the lobby as Host or Client, in the world at protocol 6, another player in the roster), read as
/// build 22's B3 events read them.
fn session_now() -> (bool, bool, bool) {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| {
        let lobby = matches!(crate::session::read(s).lobby_state, LobbyState::Host | LobbyState::Client);
        // SAFETY: the protocol word of the live session manager the SDK just handed out.
        let protocol = unsafe { ((s as *const CSSessionManager as usize + 0x10) as *const u32).read_volatile() };
        let world = lobby && protocol == 6;
        (lobby, world, world && s.players.iter().any(|p| !p.is_local_player))
    })
    .unwrap_or((false, false, false))
}

/// Per frame on the game thread (`features/session_actions.rs` `module_ticks`); the work every [`WORK_EVERY_MS`].
pub(crate) fn tick() {
    if catch_unwind(AssertUnwindSafe(work)).is_err() {
        // A panic (none is expected) leaves its state unknown: nothing new runs.
        all_off();
    }
}

fn all_off() {
    FAST_OK.store(false, Ordering::Relaxed);
    NOT_HERE.store(0, Ordering::Relaxed);
    if let Ok(mut r) = ROSTER_NOW.try_lock() {
        r.clear();
    }
    if let Ok(mut w) = FAST_WORDS.try_lock() {
        w.clear();
    }
    CLAIM_LOG_PEER.store(0, Ordering::Relaxed);
    PARRY_APPLY_PEER.store(0, Ordering::Relaxed);
    store_sole(&[]);
    OWN_SOLE.store(false, Ordering::Relaxed);
}

fn work() {
    let now = crate::net_watch::mono_ms();
    let Ok(mut g) = STATE.try_lock() else { return };
    let st = g.get_or_insert_with(State::new);
    if now < st.next_work {
        return;
    }
    st.next_work = now + WORK_EVERY_MS;
    let (lobby, world, others) = session_now();
    match phase(lobby, world, others) {
        Phase::Over => {
            if st.phase != Phase::Over {
                session_over(st);
            }
            return;
        }
        // A load before this session's first frame in the world waits; one inside the session keeps everything and
        // goes on with the last roster (nothing pauses here: spec 03 pauses on loads itself).
        Phase::Load if st.phase == Phase::Over => return,
        Phase::Load => {
            // This game's own load: nobody's hellos count as unanswered until it is back in the world.
            st.phase = Phase::Load;
            st.here.clear();
            st.copy_since.clear();
            // This game's own load pauses spec 03 by itself.
            NOT_HERE.store(0, Ordering::Relaxed);
        }
        Phase::Live => {
            if st.phase == Phase::Over {
                LINES.store(0, Ordering::Relaxed);
                st.clock.restart();
                st.roster_read = None;
            }
            st.phase = Phase::Live;
            if st.roster_read.is_none_or(|r| now.saturating_sub(r) >= ROSTER_EVERY_MS) {
                st.roster_read = Some(now);
                let roster = crate::net_watch::other_members();
                if !same_roster(&roster, &st.roster) {
                    // A roster change: every count from 0, and a hello at once; a member that left is forgotten.
                    st.clock.restart();
                    // Review of spec 2026-12-08/14: the per-key log budgets start over on a join or a leave too.
                    crate::world_load::roster_changed();
                    for m in left_roster(&st.roster, &roster) {
                        st.hellos.forget(m);
                    }
                    st.roster = roster;
                }
                let copies: Vec<(u64, bool)> =
                    crate::show_players::copy_views().iter().map(|c| (c.steam_id, !c.hidden || c.fading)).collect();
                st.here = in_world(&st.roster, &copies, &mut st.copy_since, now);
                NOT_HERE.store(first_absent(&st.roster, &st.here).unwrap_or(0), Ordering::Relaxed);
                if let Ok(mut r) = ROSTER_NOW.try_lock() {
                    r.clone_from(&st.roster);
                }
            }
        }
    }
    let own = combat::own_caps(offers());
    if own != st.own {
        st.own = own;
        st.answer_now = true;
    }
    OWN_SOLE.store(own & caps::PARRY_SOLE != 0, Ordering::Relaxed);
    send(st, now);
    for m in st.clock.newly_quiet(&st.roster, &st.hellos, now) {
        line(|| {
            format!(
                "combat_caps: {} has not answered {} hellos - asking every 5 minutes (an older build?)",
                peer_tag(m),
                combat::HELLOS_BEFORE_QUIET
            )
        });
    }
    decide(st, now);
    let fight = crate::boss_rules::fight_on();
    if fight && !st.fight {
        let tags = |peer: Option<u64>| peer.map_or("nobody".to_string(), peer_tag);
        line(|| {
            format!(
                "combat_caps: boss fight started: fast enemy sync {}, parry claims with {}, claim logging with {}",
                if fast_enemy_ok() { "on" } else { "off" },
                tags(parry_apply_peer()),
                tags(claim_log_peer())
            )
        });
    }
    st.fight = fight;
}

/// The hello, when one is due or an answer is owed.
fn send(st: &mut State, now: u64) {
    let answer = std::mem::take(&mut st.answer_now);
    if st.roster.is_empty() {
        return;
    }
    let Some(mask) = combat::hello_mask(st.own, st.offered) else { return };
    if !answer && !st.clock.due(&st.roster, &st.hellos, now) {
        return;
    }
    crate::progress::report(KIND_COMBAT_HELLO, u32::from(mask), combat::hello_text(mask));
    st.offered = mask != 0;
    if st.sent_mask != Some(mask) {
        st.sent_mask = Some(mask);
        line(|| format!("combat_caps: hello sent (can: {})", caps::names(mask)));
    }
    st.clock.sent(&st.roster, &st.here, &st.hellos, now);
}

/// The atomics specs 03-05 read, and their lines on a change.
fn decide(st: &mut State, now: u64) {
    let fast = combat::every_game(caps::FAST_ENEMY, st.own, &st.roster, &st.hellos, now);
    FAST_OK.store(fast.is_ok(), Ordering::Relaxed);
    let text = fast_text(fast, peer_tag);
    if st.fast_line.as_deref() != Some(text.as_str()) {
        line(|| format!("combat_caps: fast enemy sync {text}"));
        if let Ok(mut w) = FAST_WORDS.try_lock() {
            w.clone_from(&text);
        }
        st.fast_line = Some(text);
    }
    for (cap, name) in PAIRS {
        let peer = pair_peer(cap, st.own, &st.roster, &st.hellos, now);
        match cap {
            caps::PARRY_APPLY => PARRY_APPLY_PEER.store(peer.unwrap_or(0), Ordering::Relaxed),
            caps::CLAIM_LOG => CLAIM_LOG_PEER.store(peer.unwrap_or(0), Ordering::Relaxed),
            _ => store_sole(&pair_peers(cap, st.own, &st.roster, &st.hellos, now)),
        }
        for &m in &st.roster {
            let tag = peer_tag(m);
            let text = pair_text(combat::pair_why(cap, st.own, m, &st.hellos, now), &tag);
            if st.pair_lines.get(&(cap, m)) != Some(&text) {
                line(|| format!("combat_caps: {name} with {tag} {text}"));
                st.pair_lines.insert((cap, m), text);
            }
        }
    }
}

/// The session ended: everything off at once, and forgotten (the next session starts with new hellos).
fn session_over(st: &mut State) {
    all_off();
    if st.sent_mask.is_some() || st.fast_line.as_deref().is_some_and(|t| t.starts_with("on")) {
        line(|| "combat_caps: session over - fast enemy sync and parry claims off".to_string());
    }
    let next_work = st.next_work;
    *st = State { next_work, ..State::new() };
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: u64 = 0x1100_0000_0000_0001;
    const B: u64 = 0x1100_0000_0000_0002;

    #[test]
    fn the_phase_follows_the_lobby_the_world_and_the_roster() {
        assert_eq!(phase(false, false, false), Phase::Over);
        assert_eq!(phase(false, true, true), Phase::Over);
        // In the world with nobody else: over (a guest's leave empties the host's roster).
        assert_eq!(phase(true, true, false), Phase::Over);
        // A load inside the session (lobby kept, protocol not 6): the roster is not trusted, nothing ends.
        assert_eq!(phase(true, false, false), Phase::Load);
        assert_eq!(phase(true, false, true), Phase::Load);
        assert_eq!(phase(true, true, true), Phase::Live);
    }

    #[test]
    fn a_member_is_in_the_world_once_its_copy_is_drawn_fading_or_here_a_minute() {
        let mut since = HashMap::new();
        // The guest in its join load: no copy, or a hidden one.
        assert!(in_world(&[A], &[], &mut since, 0).is_empty());
        assert!(in_world(&[A], &[(A, false)], &mut since, 1_000).is_empty());
        assert!(in_world(&[A], &[(A, false)], &mut since, 1_000 + HIDDEN_IN_WORLD_MS - 1).is_empty());
        // Drawn (its own game's "in the world" event): in the world.
        assert_eq!(in_world(&[A], &[(A, true)], &mut since, 2_000), [A]);
        // Hidden for good (a copy the game left invisible): in the world after a minute.
        assert_eq!(in_world(&[A], &[(A, false)], &mut since, 1_000 + HIDDEN_IN_WORLD_MS), [A]);
        // Its copy gone (a reload): out, and its minute starts again.
        assert!(in_world(&[A], &[], &mut since, 70_000).is_empty());
        assert!(in_world(&[A], &[(A, false)], &mut since, 71_000).is_empty());
        assert!(since.contains_key(&A));
        // Only roster members; the roster's order.
        assert_eq!(in_world(&[B, A], &[(A, true), (B, true), (7, true)], &mut since, 72_000), [B, A]);
        assert!(in_world(&[], &[(A, true)], &mut since, 72_000).is_empty());
    }

    /// Spec 03 review: a member that left the roster is forgotten (its hello no longer counts if it comes back within
    /// 90 s), and the first member not in the world here is the one spec 03's pause names.
    #[test]
    fn a_member_that_left_is_forgotten_and_one_not_here_is_named() {
        assert_eq!(left_roster(&[A, B], &[A]), [B]);
        assert!(left_roster(&[A], &[A, B]).is_empty(), "a member that joined is not forgotten");
        assert!(left_roster(&[], &[A]).is_empty());
        let mut h = Hellos::default();
        h.heard(A, caps::ALL, 0);
        h.heard(B, caps::ALL, 0);
        for m in left_roster(&[A, B], &[A]) {
            h.forget(m);
        }
        // B back within 90 s, still in its join load: unheard, so fast enemy sync is off for it.
        assert_eq!(combat::every_game(caps::FAST_ENEMY, caps::ALL, &[A, B], &h, 30_000), Err(NotAll::Unheard(B)));
        assert_eq!(first_absent(&[A, B], &[A]), Some(B));
        assert_eq!(first_absent(&[B, A], &[]), Some(B));
        assert_eq!(first_absent(&[A, B], &[B, A]), None);
        assert_eq!(first_absent(&[], &[]), None);
    }

    #[test]
    fn a_roster_change_is_a_change_of_players_not_of_order() {
        assert!(same_roster(&[A, B], &[B, A]));
        assert!(same_roster(&[], &[]));
        assert!(!same_roster(&[A], &[A, B]));
        assert!(!same_roster(&[A], &[B]));
    }

    #[test]
    fn claims_go_to_the_first_roster_member_both_can_with() {
        let mut h = Hellos::default();
        h.heard(B, caps::PARRY_APPLY | caps::CLAIM_LOG, 0);
        h.heard(A, caps::CLAIM_LOG, 0);
        let own = caps::ALL;
        assert_eq!(pair_peer(caps::PARRY_APPLY, own, &[A, B], &h, 1), Some(B));
        assert_eq!(pair_peer(caps::CLAIM_LOG, own, &[A, B], &h, 1), Some(A));
        // Not offered here: nobody; a peer outside the roster is never picked.
        assert_eq!(pair_peer(caps::PARRY_APPLY, caps::CLAIM_LOG, &[A, B], &h, 1), None);
        assert_eq!(pair_peer(caps::PARRY_APPLY, own, &[A], &h, 1), None);
        // Stale: nobody.
        assert_eq!(pair_peer(caps::CLAIM_LOG, own, &[A, B], &h, 1 + combat::HELLO_FRESH_MS), None);
    }

    /// Plan 2026-12-08/05: one parry verdict holds per copy, with every roster member whose fresh hello offers it.
    #[test]
    fn one_parry_verdict_holds_with_every_member_that_offers_it() {
        let mut h = Hellos::default();
        h.heard(A, caps::ALL, 0);
        h.heard(B, caps::ALL & !caps::PARRY_SOLE, 0);
        assert_eq!(pair_peers(caps::PARRY_SOLE, caps::ALL, &[A, B], &h, 1), [A]);
        h.heard(B, caps::ALL, 0);
        assert_eq!(pair_peers(caps::PARRY_SOLE, caps::ALL, &[A, B], &h, 1), [A, B]);
        assert!(pair_peers(caps::PARRY_SOLE, caps::ALL & !caps::PARRY_SOLE, &[A, B], &h, 1).is_empty());
        assert!(pair_peers(caps::PARRY_SOLE, caps::ALL, &[A, B], &h, 1 + combat::HELLO_FRESH_MS).is_empty());
        store_sole(&[A]);
        assert!(sole_with(A) && !sole_with(B) && !sole_with(0) && any_sole());
        store_sole(&[]);
        assert!(!sole_with(A) && !any_sole());
    }

    #[test]
    fn the_log_words_name_the_reason() {
        let tag = |id: u64| format!("p{id}");
        assert_eq!(fast_text(Ok(()), tag), "on (every game can)");
        assert_eq!(fast_text(Err(NotAll::OwnOff), tag), "off (this game cannot)");
        assert_eq!(fast_text(Err(NotAll::NoOtherPlayer), tag), "off (no other player)");
        assert_eq!(fast_text(Err(NotAll::Unheard(3)), tag), "off (p3 not heard)");
        assert_eq!(fast_text(Err(NotAll::Lacks(4)), tag), "off (p4 cannot)");
        assert_eq!(pair_text(Pair::Both, "t"), "on (both can)");
        assert_eq!(pair_text(Pair::OwnOff, "t"), "off (this game cannot)");
        assert_eq!(pair_text(Pair::PeerLacks, "t"), "off (t cannot)");
        assert_eq!(pair_text(Pair::Unheard, "t"), "off (not heard)");
    }

    #[test]
    fn the_hello_kind_is_new() {
        // Research 2: 48 (build 23's highest is 47; the fix batch takes 51-61).
        assert_eq!(KIND_COMBAT_HELLO, 48);
        for used in [
            crate::net_watch::KIND_TIME_PING,
            crate::net_watch::KIND_TIME_PONG,
            crate::net_watch::KIND_LOADING,
            crate::cutscene_watch::KIND_SCENE_END,
            crate::session_flow::KIND_SESSION,
            crate::show_players::KIND_LOADED,
            crate::spectate_items::KIND_SKILL,
            crate::solo_rules::KIND_OWNERS_PLEASE,
        ] {
            assert_ne!(used, KIND_COMBAT_HELLO);
        }
    }

    #[test]
    fn nothing_built_yet_offers_nothing() {
        // With no hook installed (the tests install none), this game's mask is 0 whatever the switches say: no hello,
        // exactly build 23. Spec 03 fills in its fields from its hooks.
        let o = offers();
        assert!(!o.timer_hook && !o.enemy_floor && !o.smooth_without_floor);
        assert_eq!(o.fast_enemy_sync, crate::solo_rules::live_fast_enemy_sync());
        assert_eq!(combat::own_caps(o), 0);
        assert_eq!(combat::hello_mask(combat::own_caps(offers()), false), None);
    }

    /// Spec 03: `FAST_ENEMY` needs the switch, the timer hook and the floor (research 4: no other smooth path);
    /// `ENEMY_FLOOR` the floor alone.
    #[test]
    fn fast_enemy_sync_is_offered_only_with_its_hook_and_the_floor() {
        let all = Offers { fast_enemy_sync: true, timer_hook: true, enemy_floor: true, ..Offers::default() };
        assert_eq!(combat::own_caps(all), caps::FAST_ENEMY | caps::ENEMY_FLOOR);
        assert_eq!(combat::own_caps(Offers { enemy_floor: false, ..all }), 0, "the floor rolled back: neither");
        assert_eq!(combat::own_caps(Offers { timer_hook: false, ..all }), caps::ENEMY_FLOOR);
        assert_eq!(combat::own_caps(Offers { fast_enemy_sync: false, ..all }), caps::ENEMY_FLOOR);
    }
}
