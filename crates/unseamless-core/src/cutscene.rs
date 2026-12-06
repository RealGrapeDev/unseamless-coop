//! The cutscene end decisions (docs/plans/2026-12-05b/01-cutscene-end-black-screen.md): pure, host-tested.
//!
//! Build 20, live: the guest followed the host's rest reset 1.7 s into Melina's scene, its cutscene manager then
//! stopped in its end wait (state 0x401: the world-ready check `0x140622A10` kept answering "not ready"), its game
//! stopped reading the host's messages, the network library closed the host's connection for an empty receive pool
//! and the trip home waited for the scene forever (a black screen until Alt+F4).
//!
//! Two decisions live here; the cdylib reads the game and acts:
//! - [`reset_due`]: a world reset that came in while this game's cutscene, a load or a map exit ran waits until the
//!   scene has been over for [`RESET_QUIET`], and is dropped when this game loaded meanwhile (the load reset the
//!   world already).
//! - [`end_wait_action`]: whether an end wait that did not pass by itself is closed now, and by which rule.

use std::time::{Duration, Instant};

/// How long the scene must have been over before a deferred world reset runs. The Grafted Scion's scripted loss
/// chains two cutscenes with a 40 ms (host) / 70 ms (guest) gap; a reset in that gap is what the deferral avoids.
pub const RESET_QUIET: Duration = Duration::from_secs(1);

/// R1: a guest's pending hold (time/lighting) is closed once it is this old AND the host's scene ended at least this
/// long ago (review 2026-12-05: "1 s after the host's end", as the switch text and the spec's failure paths say).
pub const R1_AFTER: Duration = Duration::from_secs(1);
/// R1: ... or this long after it began, when no end of the host's scene was seen.
pub const R1_MAX: Duration = Duration::from_secs(3);
/// R2: an end wait of a game that has left its session is closed after this long.
pub const R2_AFTER: Duration = Duration::from_secs(2);
/// R3: an end wait while the map exit (the trip home or any other exit) has started is closed after this long.
pub const R3_AFTER: Duration = Duration::from_secs(3);
/// R3: the map exit's state from which it counts as started (build 20: 0 -> 5 -> 7, then stuck at 7).
pub const R3_MAP_EXIT_STATE: u8 = 5;
/// R4: the last resort in a session, any hold.
pub const R4_AFTER: Duration = Duration::from_secs(20);

/// What a deferred world reset does now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResetStep {
    /// Run it.
    Run,
    /// Keep it.
    Wait,
    /// Forget it: this game loaded since it came in.
    Drop,
}

/// A world reset seen at load `load_at`: run it when nothing is busy and the scene has been over for [`RESET_QUIET`],
/// drop it when this game loaded since (`load_now` differs).
pub fn reset_due(busy: bool, idle_for: Duration, load_at: u32, load_now: u32) -> ResetStep {
    if load_now != load_at {
        ResetStep::Drop
    } else if busy || idle_for < RESET_QUIET {
        ResetStep::Wait
    } else {
        ResetStep::Run
    }
}

/// This game's role in its session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Host,
    Client,
    Alone,
}

/// This game and a session, for the end wait.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Session {
    /// In a session now (the lobby reads Host or Client).
    In,
    /// Not in a session now, but this scene began in one or a session was seen while the end wait held: the game is
    /// going home (build 20's guest).
    Left,
    /// Not in a session, and none during this scene: plain single-player play, where the game's own end wait is
    /// never shortened by R2.
    Never,
}

/// What an end wait holds on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoldClass {
    /// Only the end-of-scene time/lighting change (which the host owns in a session).
    Pending,
    /// The player, the area or anything else.
    Area,
}

/// The area chain's (`0x140622100`) answer inside one call of the end wait.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chain {
    Pass,
    Fail,
    /// Not called in that call (the player has no hit object, or the call stopped before it).
    NotRun,
}

/// The class of an end wait that answered "not ready" (pure). The world-ready check reaches its time/lighting part only
/// with a main player, FieldArea+0x118 at 0 and the area chain passed or not run; that part can hold only while the
/// end block has work (`block_pending`: the lighting id at +0x180 is not 0xFFFF or the clock flag at +0x188 is set),
/// otherwise the check clears the block and passes. Anything else is an area hold.
pub fn hold_class(player: bool, area_busy: u32, chain: Chain, block_pending: bool) -> HoldClass {
    if player && area_busy == 0 && chain != Chain::Fail && block_pending {
        HoldClass::Pending
    } else {
        HoldClass::Area
    }
}

/// Whether the end block at FieldArea +0x180 still has work (pure): a lighting id other than 0xFFFF, or the clock flag.
pub fn block_pending(light_id: u16, clock_flag: u8) -> bool {
    light_id != 0xFFFF || clock_flag != 0
}

/// Which rule closed an end wait.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    /// A guest's pending hold, the host's scene ended.
    R1HostEnded,
    /// A guest's pending hold, no end of the host's scene seen in [`R1_MAX`].
    R1Timeout,
    /// The game has left its session.
    R2NoSession,
    /// The map exit started.
    R3MapExit,
    /// The last resort in a session.
    R4Area,
}

/// What the end wait does now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndWait {
    Wait,
    Release(Rule),
}

/// The end wait's decision (pure), in this order:
/// - at most one release per cutscene;
/// - a game that has left its session: after [`R2_AFTER`], any class, any role;
/// - the map exit has started (state [`R3_MAP_EXIT_STATE`] or more): after [`R3_AFTER`], any class, any role;
/// - a guest in a session holding on the time/lighting only: when the hold is [`R1_AFTER`] old and the host's scene
///   ended at least [`R1_AFTER`] ago, else after [`R1_MAX`] (the host is never released by R1);
/// - in a session: after [`R4_AFTER`], any class, any role.
pub fn end_wait_action(
    role: Role,
    session: Session,
    class: HoldClass,
    held_for: Duration,
    host_end_age: Option<Duration>,
    map_exit_state: u8,
    released_this_scene: bool,
) -> EndWait {
    if released_this_scene {
        return EndWait::Wait;
    }
    if session == Session::Left && held_for >= R2_AFTER {
        return EndWait::Release(Rule::R2NoSession);
    }
    if map_exit_state >= R3_MAP_EXIT_STATE && held_for >= R3_AFTER {
        return EndWait::Release(Rule::R3MapExit);
    }
    if role == Role::Client && session == Session::In && class == HoldClass::Pending && held_for >= R1_AFTER {
        if host_end_age.is_some_and(|age| age >= R1_AFTER) {
            return EndWait::Release(Rule::R1HostEnded);
        }
        if held_for >= R1_MAX {
            return EndWait::Release(Rule::R1Timeout);
        }
    }
    if session == Session::In && held_for >= R4_AFTER {
        return EndWait::Release(Rule::R4Area);
    }
    EndWait::Wait
}

/// How long ago the host's scene ended, counted only when that end came at or after this game's scene began (pure):
/// an end of an earlier scene says nothing about this one.
pub fn host_end_age(host_end: Option<Instant>, scene_started: Instant, now: Instant) -> Option<Duration> {
    host_end.filter(|t| *t >= scene_started).map(|t| now.saturating_duration_since(t))
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn s(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    #[test]
    fn a_reset_waits_for_the_scene_and_then_a_quiet_second() {
        assert_eq!(reset_due(true, Duration::ZERO, 4, 4), ResetStep::Wait);
        assert_eq!(reset_due(true, Duration::MAX, 4, 4), ResetStep::Wait, "busy wins over a long idle");
        // The Scion's chained cutscenes: the guest's gap between them was 70 ms.
        assert_eq!(reset_due(false, s(70), 4, 4), ResetStep::Wait);
        assert_eq!(reset_due(false, s(999), 4, 4), ResetStep::Wait);
        assert_eq!(reset_due(false, s(1000), 4, 4), ResetStep::Run);
        assert_eq!(reset_due(false, Duration::MAX, 4, 4), ResetStep::Run, "no scene since the start");
    }

    #[test]
    fn a_reset_after_a_load_is_dropped() {
        assert_eq!(reset_due(false, s(5000), 4, 5), ResetStep::Drop);
        assert_eq!(reset_due(true, Duration::ZERO, 4, 5), ResetStep::Drop, "the load reset the world, busy or not");
        assert_eq!(reset_due(false, s(5000), u32::MAX, 0), ResetStep::Drop, "the counter wrapping is a load too");
    }

    #[test]
    fn the_host_is_never_released_by_r1() {
        for held in [s(1000), s(2900), s(3000), s(19_900)] {
            for end in [None, Some(s(500))] {
                assert_eq!(end_wait_action(Role::Host, Session::In, HoldClass::Pending, held, end, 0, false), EndWait::Wait);
                assert_eq!(end_wait_action(Role::Alone, Session::In, HoldClass::Pending, held, end, 0, false), EndWait::Wait);
            }
        }
        // ...nor a guest's area hold before 20 s.
        assert_eq!(end_wait_action(Role::Client, Session::In, HoldClass::Area, s(3000), Some(s(1)), 0, false), EndWait::Wait);
    }

    #[test]
    fn a_pending_hold_releases_1_s_after_the_hosts_end_or_at_3_s() {
        let at = |held, end| end_wait_action(Role::Client, Session::In, HoldClass::Pending, held, end, 0, false);
        assert_eq!(at(s(500), Some(s(100))), EndWait::Wait);
        // Review 2026-12-05: 1 s after the host's end, not on the call its end arrives.
        assert_eq!(at(s(1000), Some(s(100))), EndWait::Wait, "the host ended 0.1 s ago");
        assert_eq!(at(s(1900), Some(s(999))), EndWait::Wait);
        assert_eq!(at(s(2000), Some(s(1000))), EndWait::Release(Rule::R1HostEnded));
        // The host ended long before (it skipped): the hold itself must still be 1 s old.
        assert_eq!(at(s(999), Some(s(8000))), EndWait::Wait);
        assert_eq!(at(s(1000), Some(s(8000))), EndWait::Release(Rule::R1HostEnded));
        assert_eq!(at(s(2900), None), EndWait::Wait);
        assert_eq!(at(s(3000), None), EndWait::Release(Rule::R1Timeout));
        assert_eq!(at(s(3000), Some(s(200))), EndWait::Release(Rule::R1Timeout), "at most 3 s, a recent end or not");
    }

    #[test]
    fn an_area_hold_waits_20_s() {
        for role in [Role::Client, Role::Host] {
            assert_eq!(end_wait_action(role, Session::In, HoldClass::Area, s(19_900), Some(s(1)), 0, false), EndWait::Wait);
            assert_eq!(end_wait_action(role, Session::In, HoldClass::Area, s(20_000), None, 0, false), EndWait::Release(Rule::R4Area));
        }
    }

    #[test]
    fn out_of_a_session_releases_at_2_s() {
        for role in [Role::Host, Role::Client, Role::Alone] {
            for class in [HoldClass::Pending, HoldClass::Area] {
                assert_eq!(end_wait_action(role, Session::Left, class, s(1900), None, 0, false), EndWait::Wait);
                assert_eq!(end_wait_action(role, Session::Left, class, s(2000), None, 0, false), EndWait::Release(Rule::R2NoSession));
            }
        }
    }

    #[test]
    fn plain_single_player_keeps_the_games_own_end_wait() {
        // A game that was never in a session during the scene: no R2, no R4 (only a started map exit closes it).
        for held in [s(2000), s(20_000), s(60_000)] {
            assert_eq!(end_wait_action(Role::Alone, Session::Never, HoldClass::Area, held, None, 0, false), EndWait::Wait);
        }
        assert_eq!(end_wait_action(Role::Alone, Session::Never, HoldClass::Area, s(3000), None, 7, false), EndWait::Release(Rule::R3MapExit));
    }

    #[test]
    fn a_map_exit_releases_at_3_s() {
        // A host: out of R1's reach, before R4.
        assert_eq!(end_wait_action(Role::Host, Session::In, HoldClass::Pending, s(2900), None, 5, false), EndWait::Wait);
        assert_eq!(end_wait_action(Role::Host, Session::In, HoldClass::Pending, s(3000), None, 5, false), EndWait::Release(Rule::R3MapExit));
        // Below state 5 the exit has not started.
        assert_eq!(end_wait_action(Role::Host, Session::In, HoldClass::Area, s(3000), None, 4, false), EndWait::Wait);
        // Build 20's guest: out of the session and the exit at 7: R2 comes first.
        assert_eq!(end_wait_action(Role::Client, Session::Left, HoldClass::Area, s(3000), None, 7, false), EndWait::Release(Rule::R2NoSession));
    }

    #[test]
    fn at_most_one_release_per_scene() {
        assert_eq!(end_wait_action(Role::Client, Session::Left, HoldClass::Area, s(60_000), Some(s(1)), 7, true), EndWait::Wait);
        assert_eq!(end_wait_action(Role::Client, Session::In, HoldClass::Pending, s(3000), None, 0, true), EndWait::Wait);
        assert_eq!(end_wait_action(Role::Host, Session::In, HoldClass::Area, s(20_000), None, 0, true), EndWait::Wait);
    }

    #[test]
    fn only_the_time_and_lighting_part_makes_a_pending_hold() {
        assert_eq!(hold_class(true, 0, Chain::Pass, true), HoldClass::Pending);
        assert_eq!(hold_class(true, 0, Chain::NotRun, true), HoldClass::Pending);
        assert_eq!(hold_class(true, 0, Chain::Fail, true), HoldClass::Area);
        assert_eq!(hold_class(false, 0, Chain::Pass, true), HoldClass::Area, "no main player");
        assert_eq!(hold_class(true, 1, Chain::Pass, true), HoldClass::Area, "FieldArea+0x118 set");
        assert_eq!(hold_class(true, 0, Chain::NotRun, false), HoldClass::Area, "an empty end block cannot hold");
        assert!(block_pending(0x1234, 0));
        assert!(block_pending(0xFFFF, 1));
        assert!(!block_pending(0xFFFF, 0));
    }

    #[test]
    fn a_host_end_before_this_scene_does_not_count() {
        let start = Instant::now();
        let later = start + s(4000);
        assert_eq!(host_end_age(None, start, later), None);
        assert_eq!(host_end_age(Some(start + s(1000)), start, later), Some(s(3000)));
        assert_eq!(host_end_age(Some(start), start, later), Some(s(4000)), "the same instant counts");
        let before = start.checked_sub(s(10)).unwrap_or(start);
        if before < start {
            assert_eq!(host_end_age(Some(before), start, later), None);
        }
    }
}
