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

/// Every frame on the game thread.
pub fn tick() {
    let _ = std::panic::catch_unwind(|| {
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
