//! Fork (2026-12-01): shared progress between the games of a session (see
//! `unseamless_core::protocol::ModMessage::Progress`). The game thread [`report`]s progress its own
//! player made and [`take_received`]s what the other games reported; the co-op driver thread moves both
//! across the side channel ([`drain_outgoing`], [`deliver`]).

use std::sync::Mutex;

pub use unseamless_core::peer::ProgressEvent;

/// (kind, id, who) waiting to be sent.
static OUTGOING: Mutex<Vec<(u8, u32, String)>> = Mutex::new(Vec::new());
static RECEIVED: Mutex<Vec<ProgressEvent>> = Mutex::new(Vec::new());
const MAX_QUEUED: usize = 512;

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

/// Driver thread: hand received progress to the game thread.
pub fn deliver(events: Vec<ProgressEvent>) {
    if events.is_empty() {
        return;
    }
    if let Ok(mut q) = RECEIVED.lock() {
        for e in events {
            if q.len() < MAX_QUEUED {
                q.push(e);
            }
        }
    }
}
