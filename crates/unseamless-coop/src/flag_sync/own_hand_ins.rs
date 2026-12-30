//! What each player hands to a merchant is its own (docs/plans/2026-12-28/13-quest-and-boss-flags-are-not-held-back.md, PORT
//! item 199, live switch `story_flags_kept`). Owner, 2026-12-28: "each player has to turn their bell bearing in. So the host
//! hands it in for themselves, the guest hands it in for themselves."
//!
//! A bell bearing (or a scroll, a prayer book) is taken by the talk, which then turns the flag of that ware on in the world the
//! player is in. On a guest that is its view of the host's world, dropped when it goes home: the bearing was gone and the shop
//! there stayed shut. The flags are `unseamless_core::story_class::hand_in`'s:
//! - never sent, never taken from another game, never mirrored: nothing is unlocked by somebody else's bearing, and nobody's
//!   talk loses the offer to take its own;
//! - a guest's own hand-in is written into its own world at once, with the game's own-world setter. There, common event 60701 copies a
//!   bearing's flag to 607xx, as after any hand-in;
//! - a guest's view of the host's world shows its own hand-ins ([`tick`]): made at home or here before a load, they count for
//!   this player's shop window. The game leaves such flags off in a guest's view (it sends no map-block flag of digit 9).

use std::time::{Duration, Instant};

use super::*;

/// The guest's own hand-ins are compared with its view this often.
const EVERY: Duration = Duration::from_secs(10);
/// Compares of one load whose writes the view did not take, before this load is left alone.
const TRIES: u8 = 6;

#[derive(Default)]
struct View {
    at: Option<Instant>,
    load: u32,
    failed: u8,
}

static VIEW: Mutex<Option<View>> = Mutex::new(None);
static LINES: AtomicU32 = AtomicU32::new(0);
const LINES_MAX: u32 = 60;

/// A hand-in's flag changed here (flag_sync's after_set; `talk`: by a talk script).
pub(super) fn handed(id: u32, on: bool, talk: bool) {
    if !(on && talk) {
        return;
    }
    // A hand-in is no start-up burst, so it is kept however short ago the last load or reset was.
    let home = world_type() != 0 && keep_for_own_world(id) && home_write(id, true);
    if capped(&LINES, LINES_MAX) {
        let place = match (world_type(), home) {
            (0, _) => "this is its own world",
            (_, true) => "kept in its own world too",
            (_, false) => "NOT taken by its own world",
        };
        log::info!("flag_sync: this player handed an item in (flag {id}) - not shared, {place}");
    }
}

/// The hand-ins this player has made that its view does not show (pure).
fn missing(ids: impl Iterator<Item = u32>, view: impl Fn(u32) -> Option<bool>, own: impl Fn(u32) -> Option<bool>) -> Vec<u32> {
    ids.filter(|id| view(*id) == Some(false) && own(*id) == Some(true)).collect()
}

/// Per frame (flag_sync's tick): a guest's own hand-ins into its view of the host's world.
pub(super) fn tick(lobby: Option<LobbyState>) {
    if lobby != Some(LobbyState::Client)
        || world_type() == 0
        || !settled_in_world()
        || !crate::solo_rules::live_story_flags_kept()
    {
        return;
    }
    let load = crate::world_load::seq();
    let due = VIEW.lock().is_ok_and(|mut guard| {
        let v = guard.get_or_insert_with(View::default);
        if v.load != load {
            *v = View { load, ..View::default() };
        }
        if v.failed >= TRIES || v.at.is_some_and(|t| t.elapsed() < EVERY) {
            return false;
        }
        v.at = Some(Instant::now());
        true
    });
    if !due {
        return;
    }
    let ids = missing(story_class::hand_ins(), flag_value, home_value);
    if ids.is_empty() {
        return;
    }
    let (shown, refused): (Vec<u32>, Vec<u32>) = ids.into_iter().partition(|id| set_flag_quiet_view(*id, true));
    if !refused.is_empty()
        && let Ok(mut guard) = VIEW.lock()
        && let Some(v) = guard.as_mut()
    {
        v.failed += 1;
    }
    if capped(&LINES, LINES_MAX) {
        log::info!(
            "flag_sync: this player's own hand-ins shown in the host's world: {shown:?}{}",
            if refused.is_empty() { String::new() } else { format!("; its view did not take {refused:?}") }
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_players_own_hand_ins_are_shown_to_it() {
        // Handed in at home: 11109712 and 11109745; the view shows the second already; 11109713 is unreadable at home.
        let own = |id: u32| match id {
            11_109_712 | 11_109_745 => Some(true),
            11_109_713 => None,
            _ => Some(false),
        };
        let view = |id: u32| Some(id == 11_109_745);
        assert_eq!(missing(story_class::hand_ins(), view, own), vec![11_109_712]);
        // Nothing to show when the view cannot be read.
        assert!(missing(story_class::hand_ins(), |_| None, own).is_empty());
        // A hand-in the view shows and the own world does not have is left alone (nothing is ever turned off).
        assert!(missing([11_109_712].into_iter(), |_| Some(true), |_| Some(false)).is_empty());
    }
}
