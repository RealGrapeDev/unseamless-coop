//! A rest lock or a scene wait never outlives its event (docs/plans/2026-12-28/08-no-orphaned-rest-lock-or-scene-wait.md,
//! PORT item 193, live switch `rest_lock_guard`): the pure decisions behind the cdylib's `rest_lock.rs`.
//!
//! Static analysis of 2.7.2.0 and of its event scripts. The grace menu, Melina and standing up wait for flag 9001 to be off,
//! with no other way out. Five events set it and clear it at their own end (901, 902, 950, 3041), or leave it to the next load
//! (910). A world reset destroys and starts again every event that restarts on a rest, so one of them can end before it
//! reaches its clear, and the one stored scene wait can name an event that waits no more.

use std::time::Duration;

/// "A rest scene runs."
pub const LOCK_FLAG: u32 = 9001;
/// Leaves the lock on by design (a load clears it).
pub const KEEPS_LOCK: u32 = 910;
/// An orphaned lock is cleared after this long.
pub const CLEAR_AFTER: Duration = Duration::from_secs(1);
/// A stored wait whose event does not wait is emptied after this many frames.
pub const DROP_FRAMES: u32 = 2;

/// The event that turned the lock on, and the instruction that did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Owner {
    pub event: u32,
    pub on_at: usize,
}

/// Where the owner is now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Now {
    /// It runs no more.
    Gone,
    /// It runs, at this instruction.
    At(usize),
    /// Not readable: nothing is done about it.
    Unknown,
}

/// Whether a world reset waits: it would kill the event before it clears the lock.
pub fn defer_reset(owner: Owner, now: Now) -> bool {
    matches!(now, Now::At(i) if i >= owner.on_at)
}

/// Whether nobody is left to clear the lock: its event ended early, or was started again and is not there yet.
pub fn orphaned(owner: Owner, now: Now) -> bool {
    owner.event != KEEPS_LOCK
        && match now {
            Now::Gone => true,
            Now::At(i) => i < owner.on_at,
            Now::Unknown => false,
        }
}

/// Whether the lock is cleared now: it is on, no scene plays or is queued, and its owner has been gone for a second.
pub fn clear_lock(on: bool, scene_busy: bool, orphan_for: Option<Duration>) -> bool {
    on && !scene_busy && orphan_for.is_some_and(|d| d >= CLEAR_AFTER)
}

/// Whether the stored scene wait is emptied: its event has not been waiting for `frames` frames.
pub fn drop_wait(waiting: bool, frames: u32) -> bool {
    !waiting && frames >= DROP_FRAMES
}

#[cfg(test)]
mod tests {
    use super::*;

    const MEETING: Owner = Owner { event: 950, on_at: 33 };

    #[test]
    fn a_running_rest_event_defers_the_reset() {
        assert!(defer_reset(MEETING, Now::At(33)) && defer_reset(MEETING, Now::At(84)));
        assert!(!defer_reset(MEETING, Now::At(29)), "started again, it waits for the next rest");
        assert!(!defer_reset(MEETING, Now::Gone) && !defer_reset(MEETING, Now::Unknown));
    }

    /// 2026-12-10, the guest: a reset 2 s after 950 turned 9001 on; the new 950 ended at once, 951 being on.
    #[test]
    fn an_orphaned_lock_clears_after_a_second() {
        assert!(orphaned(MEETING, Now::Gone) && orphaned(MEETING, Now::At(0)));
        assert!(!clear_lock(true, false, Some(Duration::from_millis(900))));
        assert!(clear_lock(true, false, Some(CLEAR_AFTER)));
        assert!(!clear_lock(false, false, Some(CLEAR_AFTER)), "it is off");
        assert!(!clear_lock(true, true, Some(CLEAR_AFTER)), "a scene plays");
    }

    #[test]
    fn never_while_the_owner_runs() {
        assert!(!orphaned(MEETING, Now::At(33)) && !orphaned(MEETING, Now::At(105)));
        assert!(!orphaned(MEETING, Now::Unknown), "unreadable is not gone");
    }

    #[test]
    fn event_910_keeps_its_lock() {
        let ending = Owner { event: 910, on_at: 42 };
        assert!(!orphaned(ending, Now::Gone) && !orphaned(ending, Now::At(0)));
        assert!(defer_reset(ending, Now::At(47)), "its scene is not cut either");
    }

    #[test]
    fn no_owner_no_clear() {
        assert!(!clear_lock(true, false, None));
    }

    #[test]
    fn a_wait_goes_only_when_its_event_waits_no_more() {
        assert!(!drop_wait(true, 100));
        assert!(!drop_wait(false, 1));
        assert!(drop_wait(false, DROP_FRAMES));
    }
}
