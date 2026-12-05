//! Fork (2026-12-01): shared progress between the games of a session (see
//! `unseamless_core::protocol::ModMessage::Progress`). The game thread [`report`]s progress its own
//! player made and [`take_received`]s what the other games reported; the co-op driver thread moves both
//! across the side channel ([`drain_outgoing`], [`deliver`]).

use std::sync::Mutex;

pub use unseamless_core::peer::ProgressEvent;

/// (kind, id, who) waiting to be sent.
static OUTGOING: Mutex<Vec<(u8, u32, String)>> = Mutex::new(Vec::new());
static RECEIVED: Mutex<Vec<ProgressEvent>> = Mutex::new(Vec::new());
/// Received session goodbyes ([`crate::session_flow::KIND_SESSION`]): their own queue, so the modules that
/// take [`RECEIVED`] never see them and a full progress queue cannot drop one.
static SESSION_RECEIVED: Mutex<Vec<ProgressEvent>> = Mutex::new(Vec::new());
const MAX_QUEUED: usize = 512;
const MAX_SESSION_QUEUED: usize = 32;

/// Game thread: report a piece of progress made by this game's player `who`.
pub fn report(kind: u8, id: u32, who: String) {
    if let Ok(mut q) = OUTGOING.lock()
        && q.len() < MAX_QUEUED
    {
        q.push((kind, id, who));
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
