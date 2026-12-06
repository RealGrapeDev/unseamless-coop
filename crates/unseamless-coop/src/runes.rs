//! Fork (2026-12-02): runes in a session. Owner's rules: each player keeps their own count; whatever one
//! player earns, the other earns too; NOT shared: picking up your own lost runes, and using rune items
//! ("Using rune items are player separate"). Boss fights: a player who died and spectated gets the
//! boss's runes into their lost runes (to pick up).
//!
//! This first part only logs (both games): every change of this game's player's rune count
//! (PlayerGameData `rune_count`) and rune memory (`rune_memory`, every rune ever gained), with the
//! difference, so a live run shows which gains each game already gets (for example whether a kill in
//! the host's world credits both players in vanilla co-op).

use std::sync::Mutex;

use eldenring::cs::{CSSessionManager, GameDataMan, LobbyState};

static LAST: Mutex<Option<(u32, u32)>> = Mutex::new(None);

fn lobby() -> Option<LobbyState> {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state)
}

/// Whether this game's player is out of the world for its log lines (pure; spec 2026-12-05b/06 item 7): not active, its
/// own load runs, or its map exit is under way (state not 0; the value stays at the exit's last state while no in-game
/// step runs, as at a quit to the title).
fn out_of_world(active: bool, loading: bool, map_exit: Option<u8>) -> bool {
    !active || loading || map_exit.is_some_and(|s| s != 0)
}

/// Whether the values of this game's player may be logged now (runes, grace_watch): not while it is out of the world
/// ([`out_of_world`]). Build 20 logged `runes: count 128 -> 0` and a GameMan line while the game unloaded at a quit.
pub(crate) fn world_readable_for_logs() -> bool {
    let active = crate::sdk::with_active_main_player(|_| ()).is_some();
    !out_of_world(active, crate::join_speed::loading(), crate::join_speed::map_exit_state())
}

/// Every frame on the game thread.
pub fn tick() {
    let _ = std::panic::catch_unwind(|| {
        // Out of the world (a load, a quit): the last values are kept and compared again afterwards.
        if !world_readable_for_logs() {
            return;
        }
        let Some(now) =
            crate::sdk::with_instance::<GameDataMan, _>(|g| (g.main_player_game_data.rune_count, g.main_player_game_data.rune_memory))
        else {
            return;
        };
        let Ok(mut last) = LAST.lock() else { return };
        let before = last.replace(now);
        let Some((count, memory)) = before else { return };
        if (count, memory) == now || !crate::solo_rules::live_net_watch() {
            return;
        }
        let lobby = lobby();
        if !matches!(lobby, Some(LobbyState::Host | LobbyState::Client)) {
            return;
        }
        log::info!(
            "runes: count {count} -> {} ({:+}), memory {memory} -> {} ({:+}) — lobby {lobby:?}",
            now.0,
            i64::from(now.0) - i64::from(count),
            now.1,
            i64::from(now.1) - i64::from(memory)
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_logged_while_the_player_is_out_of_the_world() {
        assert!(!out_of_world(true, false, Some(0)), "in the world");
        assert!(!out_of_world(true, false, None), "no map exit read yet");
        assert!(out_of_world(false, false, Some(0)), "the player is not active");
        assert!(out_of_world(true, true, Some(0)), "a load runs");
        assert!(out_of_world(true, false, Some(8)), "the map exit runs (a quit to the title)");
    }
}
