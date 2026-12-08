//! A guest's "yes" to Melina's Roundtable offer (docs/plans/2026-12-07c/07-melina-on-both-screens.md, PORT item 132):
//! the pure decisions. The cdylib's flag_sync (the flag setter) and travel (the trip, the arrival state) drive them.
//!
//! In vanilla the yes only sets flags 104 (accepted) and 11109786 (the m11_10 "came with Melina" flag); common event 945
//! makes the trip (WarpPlayer m11_10_00_00, start point 11100980, popup 61000). On a guest in the host's world that event
//! cannot run (it ended at "end if 105" in its home load, or waits on "my world", which reads 0 on a client), so the
//! guest's own trip is made through the game's own WarpPlayer entry `0x1405F8DD0` with the event's arguments, seen
//! identically in both games' dumps ([`TRIP_MAP`], [`TRIP_ENTITY`], [`TRIP_POPUP`]). The warp core's return inside it
//! ([`TRIP_CORE_RET_RVA`]) is the one the existing hooks know as a guest's script trip (solo_rules keeps the guest in
//! the host's world; travel offers the host to follow).

/// Melina's acceptance and the m11_10 "came with Melina" flag: a guest's Talk set of either queues the trip.
pub const ACCEPTED: u32 = 104;
pub const CAME_WITH_MELINA: u32 = 11_109_786;
/// The Roundtable arrival flag (event 11100020 sets it, Emevd, about 1 s after the load into m11_10).
pub const ARRIVED: u32 = 105;
/// Common event 945's own "trip made" flag.
pub const TRIP_EVENT: u32 = 945;
/// Flags never shared between the games (not sent, not applied): the trip flag of one world.
pub const NEVER_SHARED: [u32; 1] = [CAME_WITH_MELINA];
/// Flags that pass the load settle on the host when they turn on just after a load into m11_10 (event-set arrival).
pub const ARRIVAL_STORY: [u32; 1] = [ARRIVED];
/// The Roundtable Hold's map block (m11_10_00_00).
pub const ROUNDTABLE_BLOCK: u32 = 0x0B0A_0000;
/// Event 945's WarpPlayer arguments: area, block, region, index; the start point; the popup id.
pub const TRIP_MAP: [u8; 4] = [11, 10, 0, 0];
pub const TRIP_ENTITY: u32 = 11_100_980;
pub const TRIP_POPUP: u32 = 61_000;
/// The WarpPlayer entry (`0x1405F8DD0`, an image offset) and the return address of its warp core call.
pub const TRIP_WARP_RVA: usize = 0x5F_8DD0;
pub const TRIP_CORE_RET_RVA: usize = 0x5F_8E5E;
/// What a guest's own save gets after its load into the Roundtable (the game's own arrival state; 11109786 back off).
pub const ARRIVAL_WRITES: [(u32, bool); 4] = [(ACCEPTED, true), (ARRIVED, true), (TRIP_EVENT, true), (CAME_WITH_MELINA, false)];

/// What a guest's yes leads to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Yes {
    /// Queue (or make) this guest's own trip.
    Trip,
    /// Not now, and why (shown to the player).
    Refuse(&'static str),
    /// Not this game's to make: its own world (the game's event 945 makes it), no session, or already queued.
    Ignore,
}

/// A trip flag set by this game's talk (pure): 104 or 11109786 turned on.
pub fn trip_flag(id: u32, on: bool, talk: bool) -> bool {
    on && talk && (id == ACCEPTED || id == CAME_WITH_MELINA)
}

/// A guest's yes (pure).
pub fn guest_yes(world_type: u8, in_session: bool, alive: bool, loading: bool, cutscene: bool, queued_this_talk: bool) -> Yes {
    if world_type == 0 || !in_session || queued_this_talk {
        return Yes::Ignore;
    }
    if !alive {
        Yes::Refuse("dead")
    } else if loading {
        Yes::Refuse("loading")
    } else if cutscene {
        Yes::Refuse("a cutscene is playing")
    } else {
        Yes::Trip
    }
}

/// The host lets an arrival flag through the load settle (pure): on [Emevd], just after a load into m11_10, off before.
pub fn arrival_story(id: u32, class_emevd: bool, after_load_into_m11_10: bool, was_off: bool) -> bool {
    ARRIVAL_STORY.contains(&id) && class_emevd && after_load_into_m11_10 && was_off
}

/// A flag never shared between the games (pure).
pub fn never_shared(id: u32) -> bool {
    NEVER_SHARED.contains(&id)
}

/// A completed load put this guest in the Roundtable (pure).
pub fn arrived(block: Option<u32>, world_type: u8) -> bool {
    world_type != 0 && block == Some(ROUNDTABLE_BLOCK)
}

/// The arrival check retries this long after the first in-world frame of a load (spec 2026-12-08/08: build 24 checked
/// once, on that first frame, probably before the block id updated, and never logged an arrival in three).
pub const ARRIVAL_WINDOW: std::time::Duration = std::time::Duration::from_secs(5);

/// The arrival check of one frame (pure).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArrivalCheck {
    /// In the Roundtable: write the arrival state, done for this load.
    Arrived,
    /// Not (yet): check again next frame.
    Wait,
    /// Not within [`ARRIVAL_WINDOW`]: log the block seen, done for this load.
    NotHere,
}

/// `wait`: live switch `roundtable_arrival_wait` (review fix: the retry is what first runs the arrival writes in play;
/// off: build 24's single check on the first in-world frame).
pub fn arrival_check(arrived: bool, since_first_frame: std::time::Duration, wait: bool) -> ArrivalCheck {
    if arrived {
        ArrivalCheck::Arrived
    } else if !wait || since_first_frame >= ARRIVAL_WINDOW {
        ArrivalCheck::NotHere
    } else {
        ArrivalCheck::Wait
    }
}

/// Whether a load that did not reach the Roundtable is logged (pure; review fix: only a load that was meant to reach it,
/// this guest's own trip or a follow of a trip there, so ordinary loads never use up the line's cap).
pub fn no_arrival_logged(world_type: u8, own_trip: bool, followed_there: bool) -> bool {
    world_type != 0 && (own_trip || followed_there)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_guest_in_another_world_gets_a_trip() {
        assert_eq!(guest_yes(1, true, true, false, false, false), Yes::Trip);
        assert!(trip_flag(104, true, true));
        assert!(trip_flag(11_109_786, true, true));
        assert!(!trip_flag(104, false, true));
        assert!(!trip_flag(104, true, false));
        assert!(!trip_flag(105, true, true));
        assert!(arrived(Some(0x0B0A_0000), 1));
        assert!(!arrived(Some(0x0B0A_0000), 0));
        assert!(!arrived(Some(0x0A00_0000), 1));
        assert!(!arrived(None, 1));
    }

    #[test]
    fn the_host_is_ignored() {
        assert_eq!(guest_yes(0, true, true, false, false, false), Yes::Ignore);
        assert_eq!(guest_yes(1, false, true, false, false, false), Yes::Ignore);
    }

    #[test]
    fn dead_loading_or_cutscene_refuse() {
        assert_eq!(guest_yes(1, true, false, false, false, false), Yes::Refuse("dead"));
        assert_eq!(guest_yes(1, true, true, true, false, false), Yes::Refuse("loading"));
        assert_eq!(guest_yes(1, true, true, false, true, false), Yes::Refuse("a cutscene is playing"));
    }

    #[test]
    fn one_trip_per_talk() {
        assert_eq!(guest_yes(1, true, true, false, false, true), Yes::Ignore);
    }

    #[test]
    fn flag_105_passes_only_on_a_real_arrival() {
        assert!(arrival_story(105, true, true, true));
        assert!(!arrival_story(105, false, true, true));
        assert!(!arrival_story(105, true, false, true));
        assert!(!arrival_story(105, true, true, false));
    }

    #[test]
    fn other_emevd_flags_in_the_settle_are_held() {
        for id in [104, 945, 71190, 11_109_786, 10_009_655] {
            assert!(!arrival_story(id, true, true, true), "{id}");
        }
    }

    #[test]
    fn flag_11109786_never_shared() {
        assert!(never_shared(11_109_786));
        assert!(!never_shared(104));
        assert!(!never_shared(105));
        assert_eq!(ARRIVAL_WRITES.iter().find(|(id, _)| *id == 11_109_786), Some(&(11_109_786, false)));
        assert!(ARRIVAL_WRITES.iter().filter(|(id, _)| *id != 11_109_786).all(|(_, on)| *on));
        assert_eq!(ROUNDTABLE_BLOCK, u32::from_be_bytes(TRIP_MAP));
    }

    /// Spec 2026-12-08/08: the arrival is checked every frame for up to five seconds after a load, then the block seen
    /// is logged.
    #[test]
    fn the_arrival_is_checked_for_five_seconds() {
        use std::time::Duration;
        assert_eq!(arrival_check(false, Duration::ZERO, true), ArrivalCheck::Wait);
        assert_eq!(arrival_check(false, Duration::from_millis(4_999), true), ArrivalCheck::Wait);
        assert_eq!(arrival_check(true, Duration::from_millis(4_999), true), ArrivalCheck::Arrived);
        assert_eq!(arrival_check(false, ARRIVAL_WINDOW, true), ArrivalCheck::NotHere);
        assert_eq!(arrival_check(true, ARRIVAL_WINDOW, true), ArrivalCheck::Arrived);
        // The switch off: build 24's one check on the first frame.
        assert_eq!(arrival_check(false, Duration::ZERO, false), ArrivalCheck::NotHere);
        assert_eq!(arrival_check(true, Duration::ZERO, false), ArrivalCheck::Arrived);
    }

    /// Review fix: "no arrival" is logged only for a guest's load meant to reach the Roundtable.
    #[test]
    fn no_arrival_is_logged_only_for_a_trip_there() {
        assert!(no_arrival_logged(1, true, false));
        assert!(no_arrival_logged(1, false, true));
        assert!(!no_arrival_logged(1, false, false));
        assert!(!no_arrival_logged(0, true, true));
    }
}
