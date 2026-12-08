//! A boss clear keeps the session: the pure decisions behind the cdylib's `boss_clear.rs`, the guard in `net_watch.rs`
//! and the reason text of `stay_connected.rs` (docs/plans/2026-12-07b/02-boss-clear-keeps-session.md, live switches
//! `boss_clear_stays`, `unread_guard`, `boss_clear_watch`; PORT item 121).
//!
//! Static analysis of 2.7.2.0 (read-only; addresses and words only). The original game's boss clear is a chain of Lua
//! event functions, each registered under its name (CSLuaEventMsgExec_Func objects; the dispatcher ignores what they
//! return), scheduled in the event group 4050 with timers:
//! - `BlockClear2` (`0x140598260`, at the kill) schedules `BlockClear2_1` at +5 s, `GetBlockClearBonus`, and on a white
//!   phantom's game only `BlockClear_LeaveAction1` at +11 s;
//! - `BlockClear2_1` (`0x140598910`, the reward) sets PartyMemberInfo+0x1A1 and schedules `BlockClear2_2` at +2 s;
//! - `BlockClear2_2` (`0x140598AA0`) sends event 4063 (0xFDF) on a phantom's game and schedules `BlockClear2_3` and
//!   `BlockClear2_3Leave` at +8 s (the kill + 15 s);
//! - `BlockClear_LeaveAction1` (`0x140598E70`) sends event 4051 (0xFD3) to every game, its own included; the function
//!   that event runs, `BlockClear_LeaveAction2` (`0x140598E90`), fades the SENDER's character out on every other game
//!   (alpha +0x240 to 0 over 2 s, `[ChrIns+0x58]+0xE8` bit 5 cleared, a slot of the list at ChrIns+0x308 started): the
//!   guest hidden on the host with the game's name over it;
//! - `BlockClear2_3` (`0x140598B70`, the return) on a phantom's game sets GameDataMan+0x8C, changes the respawn target
//!   and sends the phantom home (the go-home `0x1405F8E70` through `0x140596450`); every path ends by clearing bits 0-1
//!   of its context's +0x88;
//! - `BlockClear2_3Leave` (`0x140598BF0`) leaves the session through the Lua thunk `0x140594120` (stay_connected
//!   suppresses it).
//!
//! An event goes out as session message 0x0e, 16 bytes: family (u32, 0x36 for these), event id (u32), two arguments.
//! The sender `0x140595510` (event context in rcx) queues the event on its own game first (the context's +0x30) and sends
//! it to the other games only when the context's byte +0x73 is set: the guest's departure keeps its own game's copy
//! (build 22's behaviour there, which may be what freed the guest at K+11) and only its network copy is held back.

use std::time::{Duration, Instant};

/// The Lua event family of the boss-clear events (the first u32 of a 0x0e message).
pub const FAMILY_EVENT: u32 = 0x36;
/// `BlockClear_LeaveAction1`'s event: every other game fades the sender's character out.
pub const EVENT_LEAVE_ACTION: u32 = 0xFD3;
/// `BlockClear2_2`'s event on a phantom's game (watched, not dropped: no hide or read stop followed it live).
pub const EVENT_RETURN_NOTICE: u32 = 0xFDF;

/// The departure events a host drops from a session member: (family, event id). R2 found one: the leave action, whose
/// receiving function hides the sender's character and after which the host stopped reading its character sync (build
/// 22, H 05:51:51.2).
pub const DEPARTURE_IDS: [(u32, u32); 1] = [(FAMILY_EVENT, EVENT_LEAVE_ACTION)];

/// The session as this game sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lobby {
    None,
    Host,
    Client,
}

/// The chain's functions this module decides for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handler {
    /// `BlockClear2_1`: the reward (never skipped: no item is blocked).
    Reward,
    /// `BlockClear2_3`: the phantom's return home.
    Return,
    /// `BlockClear_LeaveAction1`: the departure event's network copy (its own game's copy always runs).
    DepartureSend,
}

/// Whether a chain function runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gate {
    Run,
    Skip,
}

/// Whether a chain function runs on this game (pure): the return and the departure's network copy are skipped only on a
/// session guest in another's world, with the switch on; the reward always runs; anything else runs.
pub fn chain_gate(armed: bool, lobby: Lobby, remote_world: bool, h: Handler) -> Gate {
    match h {
        Handler::Reward => Gate::Run,
        Handler::Return | Handler::DepartureSend if armed && lobby == Lobby::Client && remote_world => Gate::Skip,
        Handler::Return | Handler::DepartureSend => Gate::Run,
    }
}

/// Whether a 0x0e message read from another game is dropped (pure): only with the switch on, in a session, from a session
/// member, and only an event on `ids`.
pub fn departure_drop(armed: bool, in_session: bool, from_member: bool, family: u32, id: u32, ids: &[(u32, u32)]) -> bool {
    armed && in_session && from_member && ids.contains(&(family, id))
}

/// The family and event id of a 0x0e message's first bytes (pure): None for fewer than 8 bytes.
pub fn lua_event(head: &[u8]) -> Option<(u32, u32)> {
    let family = u32::from_le_bytes(head.get(0..4)?.try_into().ok()?);
    let id = u32::from_le_bytes(head.get(4..8)?.try_into().ok()?);
    Some((family, id))
}

/// A member's per-character type is watched once it was read at least this often in a 2 s window (per-frame sync; build
/// 22's 0x01 is 60 a second, 0x18 and 0x02 come in bursts with gaps of 4-8 s in normal play).
pub const WATCH_RATE: f32 = 20.0;
/// A read window counts as steady with no gap between two reads this long or longer.
pub const STEADY_GAP: Duration = Duration::from_secs(1);
/// A type is watched only after this many steady windows in a row (6 s): a burst (0x02's 240/240/0 cycle, the 0x0e
/// death spam) never qualifies.
pub const STEADY_WINDOWS: u32 = 3;
/// The types the guard watches: the per-frame character sync, the one type a member's game sends every frame while its
/// player is in the world. Any other type can stop at the sender, which this game cannot tell from a read stop (review
/// of the guard: 0x02, 0x0e, 0x24, 0x26, 0x31 and 0x46 all come in bursts of 20 a second or more in normal play).
pub const GUARDED_KINDS: [u8; 1] = [0x01];
/// A member whose load ended this recently (or this game's own load or cutscene) is not guarded yet: its copy is being
/// made again and read again.
pub const LOAD_SETTLE: Duration = Duration::from_secs(10);
/// The re-arms a member gets in a session.
pub const REARMS_PER_MEMBER: u32 = 3;

/// Whether one closed read window was steady (pure): at least [`WATCH_RATE`] a second, no gap of [`STEADY_GAP`].
pub fn steady_window(per_s: f32, gap_max: Duration) -> bool {
    per_s >= WATCH_RATE && gap_max < STEADY_GAP
}

/// Whether a member's type is watched (pure): a guarded kind read steadily for [`STEADY_WINDOWS`] windows in a row.
pub fn watch_kind(kind: u8, steady_windows: u32) -> bool {
    GUARDED_KINDS.contains(&kind) && steady_windows >= STEADY_WINDOWS
}
/// Unread this long while the member's packets arrive: the warning.
pub const UNREAD_WARN: Duration = Duration::from_secs(3);
/// Unread this long, with the discard cleared and the pool a quarter used: the discard.
pub const UNREAD_DISCARD: Duration = Duration::from_secs(5);
/// The pool use at which the discard may start.
pub const DISCARD_POOL_USE: f32 = 0.25;
/// The member's packets count as arriving above this rate (per second).
pub const PACKETS_IN_RATE: f32 = 10.0;
/// The session protocol state of a running session.
pub const PROTOCOL_RUNNING: u32 = 6;
/// The receive pool's chunk count per connection (build 22's close line: 2048 chunks of 152 B).
pub const POOL_CHUNKS: u32 = 2048;

/// One member's per-character type as the guard follows it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TypeWatch {
    /// When this game last read one of these messages from the member.
    pub last_read: Option<Instant>,
    /// This episode's warning was written.
    pub warned: bool,
    /// This episode's re-arm was done.
    pub rearmed: bool,
}

impl TypeWatch {
    /// A read: the episode ends.
    pub fn read(&mut self, at: Instant) {
        self.last_read = Some(at);
        self.warned = false;
        self.rearmed = false;
    }

    /// Record what the caller did for a step.
    pub fn did(&mut self, g: Guard) {
        match g {
            Guard::Warn => self.warned = true,
            Guard::Rearm => self.rearmed = true,
            Guard::Nothing | Guard::Discard => {}
        }
    }
}

/// What the guard does for one watched type this step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Guard {
    Nothing,
    Warn,
    Rearm,
    Discard,
}

/// One step of the unread guard (pure). Nothing unless the member's packets arrive, the session runs (protocol 6), this
/// game is not loading and no cutscene plays. Unread [`UNREAD_WARN`]: the warning (once per episode); then the re-arm
/// (once per episode); then, only with the discard cleared, the pool at least [`DISCARD_POOL_USE`] used and unread
/// [`UNREAD_DISCARD`], the discard. A read resets the episode ([`TypeWatch::read`]).
#[allow(clippy::too_many_arguments)]
pub fn unread_step(
    w: &TypeWatch,
    now: Instant,
    packets_in: bool,
    protocol: u32,
    this_loading: bool,
    cutscene: bool,
    pool_use: Option<f32>,
    discard_ok: bool,
) -> Guard {
    if !packets_in || protocol != PROTOCOL_RUNNING || this_loading || cutscene {
        return Guard::Nothing;
    }
    let Some(last) = w.last_read else { return Guard::Nothing };
    let unread = now.saturating_duration_since(last);
    if unread < UNREAD_WARN {
        return Guard::Nothing;
    }
    if !w.warned {
        return Guard::Warn;
    }
    if !w.rearmed {
        return Guard::Rearm;
    }
    if discard_ok && unread >= UNREAD_DISCARD && pool_use.is_some_and(|u| u >= DISCARD_POOL_USE) {
        return Guard::Discard;
    }
    Guard::Nothing
}

/// The receive pool's use estimated from an unread backlog (pure): the messages the member sent since the last read at
/// the rate it was read before, over [`POOL_CHUNKS`] (one chunk each); None without a rate.
pub fn estimated_pool_use(rate_per_s: f32, unread: Duration) -> Option<f32> {
    if rate_per_s.is_nan() || rate_per_s <= 0.0 {
        return None;
    }
    Some((rate_per_s * unread.as_secs_f32() / POOL_CHUNKS as f32).min(1.0))
}

/// The leave helper's call into leave_session: its return address (rva) is what stay_connected's site A sees as caller.
pub const LEAVE_HELPER_RETURN: usize = 0x9F_9F58;
/// The go-home routine's call of the leave helper: its return address (rva).
pub const GO_HOME_RETURN: usize = 0x5F_8F02;
/// The Lua dispatcher's two calls of an event function (a function that tail-jumps to the Lua leave thunk returns here).
pub const LUA_DISPATCH_RETURNS: [usize; 2] = [0x59_798D, 0x59_799D];
/// The boss-clear event functions (`BlockClear2` .. `BlockClear_LeaveAction2`), as one rva range.
pub const BLOCK_CLEAR_FUNCTIONS: std::ops::Range<usize> = 0x59_8260..0x59_8FDB;

/// The reason a suppressed leave gives (pure): `caller` is leave_session's caller (rva), `outer` the leave helper's own
/// caller when the caller is the leave helper; `boss_recent`: a boss was defeated on this game in the last 30 s.
pub fn leave_reason(caller: usize, outer: Option<usize>, boss_recent: bool) -> &'static str {
    if caller != LEAVE_HELPER_RETURN {
        return "other";
    }
    match outer {
        Some(GO_HOME_RETURN) => "go-home",
        Some(o) if LUA_DISPATCH_RETURNS.contains(&o) || BLOCK_CLEAR_FUNCTIONS.contains(&o) => {
            if boss_recent {
                "boss clear (Lua)"
            } else {
                "Lua"
            }
        }
        _ => "other",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOBBIES: [Lobby; 3] = [Lobby::None, Lobby::Host, Lobby::Client];

    #[test]
    fn only_a_session_guest_skips_the_return_and_the_departure() {
        for h in [Handler::Return, Handler::DepartureSend] {
            for lobby in LOBBIES {
                for remote in [false, true] {
                    for armed in [false, true] {
                        let want = if armed && lobby == Lobby::Client && remote { Gate::Skip } else { Gate::Run };
                        assert_eq!(chain_gate(armed, lobby, remote, h), want, "{h:?} {lobby:?} remote {remote} armed {armed}");
                    }
                }
            }
        }
    }

    #[test]
    fn the_reward_always_runs() {
        for lobby in LOBBIES {
            for remote in [false, true] {
                for armed in [false, true] {
                    assert_eq!(chain_gate(armed, lobby, remote, Handler::Reward), Gate::Run);
                }
            }
        }
    }

    #[test]
    fn a_departure_is_dropped_only_from_a_member_in_a_session() {
        let (f, id) = DEPARTURE_IDS[0];
        assert!(departure_drop(true, true, true, f, id, &DEPARTURE_IDS));
        assert!(!departure_drop(false, true, true, f, id, &DEPARTURE_IDS), "switch off");
        assert!(!departure_drop(true, false, true, f, id, &DEPARTURE_IDS), "no session");
        assert!(!departure_drop(true, true, false, f, id, &DEPARTURE_IDS), "not a member (this game's own slot)");
        assert_eq!((f, id), (0x36, 0xFD3));
    }

    #[test]
    fn other_0x0e_ids_pass() {
        for (f, id) in [(0x36, EVENT_RETURN_NOTICE), (0x36, 0xFD4), (0x36, 0xFD6), (0x36, 0xFE0), (0x0e, 0xFA6), (0x0e, 0xFD3)] {
            assert!(!departure_drop(true, true, true, f, id, &DEPARTURE_IDS), "{f:#x} {id:#x}");
        }
    }

    #[test]
    fn a_lua_event_head_reads_family_then_id() {
        assert_eq!(lua_event(&[0x36, 0, 0, 0, 0xd3, 0x0f, 0, 0]), Some((0x36, 0xFD3)));
        assert_eq!(lua_event(&[0x0e, 0, 0, 0, 0xa6, 0x0f, 0, 0, 9, 9]), Some((0x0e, 0xFA6)));
        assert_eq!(lua_event(&[0x36, 0, 0, 0, 0xd3, 0x0f, 0]), None, "7 bytes");
        assert_eq!(lua_event(&[]), None);
    }

    fn watch(read_ago: Duration, now: Instant) -> TypeWatch {
        TypeWatch { last_read: Some(now - read_ago), ..TypeWatch::default() }
    }

    #[test]
    fn unread_watch_warns_at_3_s_then_rearms_once() {
        let now = Instant::now() + Duration::from_secs(60);
        let mut w = watch(Duration::from_millis(2900), now);
        assert_eq!(unread_step(&w, now, true, 6, false, false, None, false), Guard::Nothing);
        w = watch(UNREAD_WARN, now);
        let g = unread_step(&w, now, true, 6, false, false, None, false);
        assert_eq!(g, Guard::Warn);
        w.did(g);
        let g = unread_step(&w, now, true, 6, false, false, None, false);
        assert_eq!(g, Guard::Rearm);
        w.did(g);
        let later = now + Duration::from_secs(20);
        assert_eq!(unread_step(&w, later, true, 6, false, false, Some(0.9), false), Guard::Nothing, "once each per episode");
    }

    #[test]
    fn no_guard_during_a_load_a_cutscene_or_with_no_packets() {
        let now = Instant::now() + Duration::from_secs(60);
        let w = watch(Duration::from_secs(10), now);
        assert_eq!(unread_step(&w, now, false, 6, false, false, None, false), Guard::Nothing, "no packets");
        assert_eq!(unread_step(&w, now, true, 5, false, false, None, false), Guard::Nothing, "protocol not 6");
        assert_eq!(unread_step(&w, now, true, 6, true, false, None, false), Guard::Nothing, "this game loading");
        assert_eq!(unread_step(&w, now, true, 6, false, true, None, false), Guard::Nothing, "a cutscene");
        let never = TypeWatch::default();
        assert_eq!(unread_step(&never, now, true, 6, false, false, None, false), Guard::Nothing, "never read: not watched");
    }

    #[test]
    fn discard_only_when_cleared_and_the_pool_is_a_quarter_used() {
        let now = Instant::now() + Duration::from_secs(60);
        let mut w = watch(UNREAD_DISCARD, now);
        w.warned = true;
        w.rearmed = true;
        assert_eq!(unread_step(&w, now, true, 6, false, false, Some(0.25), true), Guard::Discard);
        assert_eq!(unread_step(&w, now, true, 6, false, false, Some(0.25), false), Guard::Nothing, "not cleared");
        assert_eq!(unread_step(&w, now, true, 6, false, false, Some(0.24), true), Guard::Nothing, "pool under a quarter");
        assert_eq!(unread_step(&w, now, true, 6, false, false, None, true), Guard::Nothing, "pool use unknown");
        let early = watch(Duration::from_millis(4900), now);
        let early = TypeWatch { warned: true, rearmed: true, ..early };
        assert_eq!(unread_step(&early, now, true, 6, false, false, Some(0.9), true), Guard::Nothing, "under 5 s");
    }

    #[test]
    fn a_read_resets_the_episode() {
        let now = Instant::now() + Duration::from_secs(60);
        let mut w = watch(Duration::from_secs(4), now);
        w.did(Guard::Warn);
        w.did(Guard::Rearm);
        w.read(now);
        assert!(!w.warned && !w.rearmed);
        assert_eq!(unread_step(&w, now + Duration::from_secs(1), true, 6, false, false, None, false), Guard::Nothing);
        assert_eq!(unread_step(&w, now + UNREAD_WARN, true, 6, false, false, None, false), Guard::Warn, "a new episode");
    }

    #[test]
    fn only_the_steady_per_frame_sync_is_watched() {
        let ms = Duration::from_millis;
        assert!(steady_window(60.0, ms(50)));
        assert!(!steady_window(60.0, STEADY_GAP), "a 1 s hole in the window");
        assert!(!steady_window(19.9, ms(50)), "under 20 a second");
        assert!(watch_kind(0x01, STEADY_WINDOWS));
        assert!(!watch_kind(0x01, STEADY_WINDOWS - 1), "not yet steady for 6 s");
        for kind in [0x02u8, 0x0e, 0x18, 0x24, 0x26, 0x31, 0x46] {
            assert!(!watch_kind(kind, 100), "{kind:#04x} can stop at the sender");
        }
    }

    #[test]
    fn the_pool_use_is_estimated_from_the_backlog() {
        assert_eq!(estimated_pool_use(0.0, Duration::from_secs(10)), None);
        let u = estimated_pool_use(60.0, Duration::from_secs(10)).unwrap();
        assert!((u - 600.0 / 2048.0).abs() < 1e-4, "{u}");
        assert_eq!(estimated_pool_use(60.0, Duration::from_secs(100)), Some(1.0), "capped");
    }

    #[test]
    fn a_suppressed_leave_names_its_path() {
        assert_eq!(leave_reason(LEAVE_HELPER_RETURN, Some(0x59_798D), true), "boss clear (Lua)");
        assert_eq!(leave_reason(LEAVE_HELPER_RETURN, Some(0x59_799D), false), "Lua");
        assert_eq!(leave_reason(LEAVE_HELPER_RETURN, Some(0x59_875A), true), "boss clear (Lua)", "BlockClear2Start's call");
        assert_eq!(leave_reason(LEAVE_HELPER_RETURN, Some(GO_HOME_RETURN), true), "go-home");
        assert_eq!(leave_reason(LEAVE_HELPER_RETURN, Some(0x12_3456), true), "other");
        assert_eq!(leave_reason(LEAVE_HELPER_RETURN, None, true), "other");
        assert_eq!(leave_reason(0xB2_58A2, Some(0x59_798D), true), "other", "not through the leave helper");
    }
}
