//! Fork (2026-12-01): shared progress between the games of a session (see
//! `unseamless_core::protocol::ModMessage::Progress`). The game thread [`report`]s progress its own
//! player made and [`take_received`]s what the other games reported; the co-op driver thread moves both
//! across the side channel ([`drain_outgoing`], [`deliver`]).

use std::sync::Mutex;
use std::thread::Thread;

pub use unseamless_core::peer::ProgressEvent;

/// (kind, id, who) waiting to be sent.
static OUTGOING: Mutex<Vec<(u8, u32, String)>> = Mutex::new(Vec::new());
static RECEIVED: Mutex<Vec<ProgressEvent>> = Mutex::new(Vec::new());
/// Received session goodbyes ([`crate::session_flow::KIND_SESSION`]): their own queue, so the modules that
/// take [`RECEIVED`] never see them and a full progress queue cannot drop one.
static SESSION_RECEIVED: Mutex<Vec<ProgressEvent>> = Mutex::new(Vec::new());
const MAX_QUEUED: usize = 512;

/// Kind 72, a guest's distance start word (builds 26 and 27; docs/plans/2026-12-09/02): the host reads the guest's copy itself
/// since build 29 (party_view.rs). Never sent; an older build's is dropped. The number is not used again.
pub(crate) const KIND_DISTANCE_START_RETIRED: u8 = 72;
const MAX_SESSION_QUEUED: usize = 32;

/// The side-channel driver's thread (coop.rs sets it at the session loop's start): a parry claim or answer wakes it.
static DRIVER: Mutex<Option<Thread>> = Mutex::new(None);

/// Driver thread: this thread runs the session loop now (docs/plans/2026-12-08/05-one-parry-verdict.md).
pub fn set_driver(thread: Thread) {
    if let Ok(mut d) = DRIVER.lock() {
        *d = Some(thread);
    }
}

/// Whether a kind wakes the driver at once (pure): the parry claim and answer words (plan 2026-12-08/05), and a pouch
/// message (plan 2026-12-09b/16: a pouch use is short).
fn wakes_driver(kind: u8) -> bool {
    kind == crate::claim_watch::KIND_PARRY_CLAIM
        || kind == crate::claim_watch::KIND_PARRY_ANSWER
        || kind == crate::spectate_items::KIND_POUCH
}

/// Game thread: report a piece of progress made by this game's player `who`.
pub fn report(kind: u8, id: u32, who: String) {
    if let Ok(mut q) = OUTGOING.lock()
        && q.len() < MAX_QUEUED
    {
        q.push((kind, id, who));
    }
    if wakes_driver(kind)
        && let Ok(d) = DRIVER.try_lock()
        && let Some(t) = d.as_ref()
    {
        t.unpark();
    }
}

/// Game thread: the progress other games reported since the last call.
pub fn take_received() -> Vec<ProgressEvent> {
    RECEIVED.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default()
}

/// Driver thread: what to send.
pub fn drain_outgoing() -> Vec<(u8, u32, String)> {
    OUTGOING.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default()
}

/// Game thread: the session goodbyes received since the last call.
pub fn take_session() -> Vec<ProgressEvent> {
    SESSION_RECEIVED.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default()
}

/// Driver thread: hand received progress to the game thread.
pub fn deliver(events: Vec<ProgressEvent>) {
    if events.is_empty() {
        return;
    }
    let (session, progress): (Vec<ProgressEvent>, Vec<ProgressEvent>) =
        events.into_iter().partition(|e| e.kind == crate::session_flow::KIND_SESSION);
    if !session.is_empty()
        && let Ok(mut q) = SESSION_RECEIVED.lock()
    {
        for e in session {
            if q.len() < MAX_SESSION_QUEUED {
                q.push(e);
            }
        }
    }
    if progress.is_empty() {
        return;
    }
    if let Ok(mut q) = RECEIVED.lock() {
        for e in progress {
            if q.len() < MAX_QUEUED {
                q.push(e);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_parry_words_wake_the_driver() {
        assert!(wakes_driver(49) && wakes_driver(50));
        assert!(!wakes_driver(48) && !wakes_driver(crate::session_flow::KIND_SESSION));
        // Plan 2026-12-09b/16: the pouch message too.
        assert!(wakes_driver(crate::spectate_items::KIND_POUCH) && !wakes_driver(crate::spectate_items::KIND_ITEMS));
    }

    #[test]
    fn session_messages_have_their_own_queue() {
        let event = |kind: u8, id: u32| ProgressEvent { from: 7, kind, id, who: "partner".to_string() };
        deliver(vec![event(1, 10), event(crate::session_flow::KIND_SESSION, crate::session_flow::BYE_LEFT), event(2, 20)]);
        let session = take_session();
        assert_eq!(session.len(), 1);
        assert_eq!((session[0].kind, session[0].id), (crate::session_flow::KIND_SESSION, crate::session_flow::BYE_LEFT));
        let progress = take_received();
        assert_eq!(progress.iter().map(|e| e.id).collect::<Vec<_>>(), [10, 20]);
        // Taken once.
        assert!(take_session().is_empty());
        // The session queue is capped on its own.
        deliver((0..40).map(|_| event(crate::session_flow::KIND_SESSION, crate::session_flow::BYE_QUIT)).collect());
        assert_eq!(take_session().len(), MAX_SESSION_QUEUED);
        assert!(take_received().is_empty());
    }
}
