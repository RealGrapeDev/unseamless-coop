//! A rest lock or a scene wait never outlives its event (docs/plans/2026-12-28/08-no-orphaned-rest-lock-or-scene-wait.md, PORT
//! item 193, live switch `rest_lock_guard`; the rules are `unseamless_core::rest_lock`). Owner: "they got stuck in the grace".
//!
//! Static analysis of 2.7.2.0 (read-only): while the event system (`[0x143D6EC60]`) updates one event, its +0x120 holds that
//! event (`0x140584172` .. `0x1405843A6`; the instruction dispatcher `0x140569040` runs in between), so the setter of flag 9001
//! knows who turns the lock on. A world reset (`0x140589C30`) destroys every event that restarts on a rest and builds it again;
//! it never empties the one stored scene wait (+0xE0..+0xFC), and while that names an event that waits no more, a later 0x68
//! for another event is popped and lost (`0x14058A6B4`).
//!
//! In a session, on every game: the event that turned 9001 on is noted; no world reset runs while it is past that instruction
//! ([`defers_reset`], solo_rules' `reset_busy`); a lock whose event is gone, or was started again, is cleared after a second;
//! a stored scene wait whose event does not wait is emptied.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::AtomicU32;
use std::time::Instant;

use unseamless_core::rest_lock::{self as rule, Now, Owner};

use crate::cutscene_watch::Running;

pub(crate) use unseamless_core::rest_lock::LOCK_FLAG;

/// The event system's "event being updated".
const CURRENT_EVENT: usize = 0x120;
const LINES_MAX: u32 = 200;
static LINES: AtomicU32 = AtomicU32::new(0);

/// The lock while it is on.
struct Lock {
    owner: Owner,
    key: u32,
    load: u32,
    /// Since when nobody is left to clear it.
    orphan: Option<Instant>,
    deferred_said: bool,
}
static LOCK: Mutex<Option<Lock>> = Mutex::new(None);
/// The stored scene wait whose event does not wait: (event, key, frames in a row).
static STALE_WAIT: Mutex<Option<(u32, u32, u32)>> = Mutex::new(None);

fn line(text: impl FnOnce() -> String) {
    if crate::door_watch::take_line(&LINES, LINES_MAX, "rest_lock: lines") {
        log::info!("{}", text());
    }
}

fn watched() -> bool {
    crate::solo_rules::live_rest_lock_guard() && crate::solo_rules::in_session()
}

/// The event whose instruction runs now, with its id.
fn running_event() -> Option<(usize, u32)> {
    let event = crate::patch::field::<usize>(crate::cutscene_watch::event_system()?, CURRENT_EVENT);
    crate::door_watch::event_of(event).map(|(id, _)| (event, id))
}

/// From flag_sync's setter hook (game thread): 9001 was set `on`.
pub(crate) fn note(on: bool) {
    if !watched() {
        return;
    }
    let by = running_event();
    let name = by.map_or("no event".to_string(), |(_, id)| format!("event {id}"));
    let Ok(mut lock) = LOCK.try_lock() else { return };
    if !on {
        if lock.take().is_some() {
            line(|| format!("rest_lock: 9001 off by {name}"));
        }
        return;
    }
    let at = by.and_then(|(event, _)| crate::door_watch::current_index(event));
    *lock = by.zip(at).map(|((event, id), on_at)| Lock {
        owner: Owner { event: id, on_at },
        key: crate::patch::field::<u32>(event, 0x38),
        load: crate::world_load::seq(),
        orphan: None,
        deferred_said: false,
    });
    line(|| format!("rest_lock: 9001 on by {name} (instruction {})", at.map_or("?".to_string(), |n| n.to_string())));
}

fn now(lock: &Lock) -> Now {
    match crate::cutscene_watch::find_running(lock.owner.event, lock.key) {
        Running::At(event) => crate::door_watch::current_index(event).map_or(Now::Unknown, Now::At),
        Running::No => Now::Gone,
        Running::Unknown => Now::Unknown,
    }
}

/// Whether a world reset waits for the event that turned the lock on.
pub(crate) fn defers_reset() -> bool {
    if !watched() {
        return false;
    }
    let Ok(mut lock) = LOCK.try_lock() else { return false };
    let Some(l) = lock.as_mut().filter(|l| l.load == crate::world_load::seq()) else { return false };
    let waits = rule::defer_reset(l.owner, now(l));
    if waits && !l.deferred_said {
        l.deferred_said = true;
        line(|| format!("rest_lock: world resets wait, event {} runs its rest scene", l.owner.event));
    }
    waits
}

/// Every frame (game thread).
pub(crate) fn tick() {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if !watched() {
            if let Ok(mut lock) = LOCK.try_lock() {
                *lock = None;
            }
            if let Ok(mut stale) = STALE_WAIT.try_lock() {
                *stale = None;
            }
            return;
        }
        if let Some((event, key)) = orphaned_lock() {
            let cleared = crate::flag_sync::write_flag(LOCK_FLAG, false);
            let what = if crate::cutscene_watch::find_running(event, key) == Running::No { "ended early" } else { "was restarted" };
            log::warn!("rest_lock: 9001 on with no owner for 1 s - {} (event {event} {what})", if cleared { "cleared" } else { "could not be cleared" });
        }
        stale_wait();
    }));
}

/// The lock's (event, key) when it is cleared now; it is forgotten then, so it is cleared once.
fn orphaned_lock() -> Option<(u32, u32)> {
    let mut lock = LOCK.try_lock().ok()?;
    // Another load clears the flag itself (common event 50).
    if lock.as_ref()?.load != crate::world_load::seq() {
        *lock = None;
        return None;
    }
    let l = lock.as_mut()?;
    let busy = crate::cutscene_watch::scene_busy();
    let orphaned = !busy && rule::orphaned(l.owner, now(l));
    l.orphan = if orphaned { l.orphan.or_else(|| Some(Instant::now())) } else { None };
    let orphan_for = l.orphan.map(|t| t.elapsed());
    let on = orphaned && crate::flag_sync::read_flag(LOCK_FLAG) == Some(true);
    if !rule::clear_lock(on, busy, orphan_for) {
        return None;
    }
    lock.take().map(|l| (l.owner.event, l.key))
}

fn stale_wait() {
    let Ok(mut stale) = STALE_WAIT.try_lock() else { return };
    let Some((event, key)) = crate::cutscene_watch::stored_wait() else {
        *stale = None;
        return;
    };
    // Not known: as if it waited.
    let waiting = crate::cutscene_watch::event_waits(event, key).unwrap_or(true);
    let frames = match *stale {
        _ if waiting => 0,
        Some((e, k, n)) if (e, k) == (event, key) => n + 1,
        _ => 1,
    };
    *stale = (!waiting).then_some((event, key, frames));
    if rule::drop_wait(waiting, frames) {
        *stale = None;
        if crate::cutscene_watch::empty_wait() {
            line(|| format!("cutscene: scene wait of event {event} emptied (it no longer waits)"));
        }
    }
}
