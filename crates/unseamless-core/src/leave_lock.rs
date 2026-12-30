//! The "going home" lock and the helper's reward: the pure decisions behind the cdylib's `leave_lock.rs`
//! (docs/plans/2026-12-28/02-the-going-home-lock-and-the-helper-reward.md, PORT item 187, live switches
//! `kept_guest_prompts` and `role_reward_veto`).
//!
//! Static analysis of 2.7.2.0 (addresses and words only). When the game believes this player is about to be sent home (a
//! helper's boss clear, a lost session, a ceremony's end) `0x140595E80` sets the event proxy's byte +0x75 and bit 0 of its
//! word +0x88. The byte is copied to the action-button manager every frame (`0x140596390`), and while it is 1 every
//! action button is refused: graces, doors, pickups, and the button that closes the reward popup. Only the proxy's
//! constructor (`0x1405920F0`, a load) clears either. This mod cancels the trip home, so it must end the lock as well.

use crate::boss_clear::{Lobby, PROTOCOL_RUNNING};

/// Bit 0: "going home" (the setter `0x140595E80`); the loss handler `0x14058E880` returns at once while it is set.
pub const HOME_GOING: u32 = 0x1;
/// Bit 1: a boss clear's or a ceremony's go-home steps run (`BlockClear2_3` ends it).
pub const HOME_STEPS: u32 = 0x2;
/// Bit 9: set by `OnKickOut`; the loss handler tests it as it tests bit 0.
pub const HOME_KICKED: u32 = 0x200;
/// The three bits that say "this game is leaving a session".
pub const HOME_LEAVING: u32 = HOME_GOING | HOME_STEPS | HOME_KICKED;
/// Bit 11: `RegistReturnTitle`, the return to the title runs.
pub const HOME_TITLE: u32 = 0x800;
/// Bit 12: the network error's return to the title waits for its dialog (`0x140604B04`).
pub const HOME_ERROR_TITLE: u32 = 0x1000;
/// Bits 5-8: the seat animation at a grace (`Lua_BonfireLoopAnimBegin`, `_1`, `End`): the player's own pose, which a load
/// would end too, but which goes on through a change of world in place.
pub const HOME_SEAT: u32 = 0x1E0;

/// What the lock's rule reads (one frame).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct View {
    /// The proxy's +0x75.
    pub lock: bool,
    /// The proxy's +0x88.
    pub word: u32,
    /// A load of this game runs.
    pub loading: bool,
    pub lobby: Lobby,
    /// The session protocol state.
    pub protocol: u32,
    /// Another player is in the session's roster.
    pub partner: bool,
    /// World type not 0: this game is in another player's world.
    pub remote_world: bool,
    /// A pseudo-multiplayer ceremony runs (its end locks the buttons for its own load).
    pub ceremony: bool,
    /// An in-place leave is between its switch and its end.
    pub switching: bool,
}

/// Why the lock goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Release {
    KeptGuest,
    Home,
}

impl Release {
    pub fn text(self) -> &'static str {
        match self {
            Release::KeptGuest => "kept guest",
            Release::Home => "home",
        }
    }
}

/// Whether the lock is released now (pure): it is on, nothing that ends in a load runs, and this game is either a guest
/// that stays in its running session, or at home. A lost session that still waits for its trip home, a lobby that is
/// leaving and a return to the title keep it.
pub fn release(v: View) -> Option<Release> {
    if !v.lock || v.loading || v.ceremony || v.word & (HOME_TITLE | HOME_ERROR_TITLE) != 0 {
        return None;
    }
    if v.remote_world {
        let stays = v.lobby == Lobby::Client && v.protocol == PROTOCOL_RUNNING && v.partner;
        return stays.then_some(Release::KeptGuest);
    }
    (!v.switching).then_some(Release::Home)
}

/// The proxy's word after a return home in place (pure): as a load leaves it (0), but for a return to the title and the
/// seat at a grace.
pub fn home_bits(word: u32) -> u32 {
    word & (HOME_TITLE | HOME_ERROR_TITLE | HOME_SEAT)
}

/// The proxy's word at the end of an in-place join (pure): the bits of an earlier leave go, so that this session's own
/// loss is handled; everything else may belong to the session that just began.
pub fn joined_bits(word: u32) -> u32 {
    word & !HOME_LEAVING
}

/// The return address (rva) of the one item-lot award in `0x1405F0400`, the reward by the player's role (RoleParam +0x3C;
/// a co-op helper's is lot 5410, a Rune Arc; the host's role has none).
pub const ROLE_REWARD_RETURN: usize = 0x5F_046E;

/// Whether an award is the helper's role reward on a guest of a co-op that goes on (pure): the guest gets what the host
/// got, through the copies of the host's rewards.
pub fn role_reward_vetoed(guest: bool, ret: usize) -> bool {
    guest && ret == ROLE_REWARD_RETURN
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A guest in the host's world, just after a boss kill (the live case: the word reads 0xB).
    const KEPT: View = View {
        lock: true,
        word: 0xB,
        loading: false,
        lobby: Lobby::Client,
        protocol: 6,
        partner: true,
        remote_world: true,
        ceremony: false,
        switching: false,
    };
    const HOME: View = View { word: 1, lobby: Lobby::None, protocol: 0, partner: false, remote_world: false, ..KEPT };

    #[test]
    fn a_kept_guest_gets_its_buttons_back() {
        assert_eq!(release(KEPT), Some(Release::KeptGuest));
        assert_eq!(release(View { lock: false, ..KEPT }), None, "nothing to release: one write per lock");
        assert_eq!(release(View { ceremony: true, ..KEPT }), None, "a ceremony ends in its own load");
    }

    #[test]
    fn a_leaving_or_lost_guest_keeps_the_lock() {
        assert_eq!(release(View { lobby: Lobby::None, ..KEPT }), None, "the trip home is on its way");
        assert_eq!(release(View { protocol: 0, ..KEPT }), None);
        assert_eq!(release(View { partner: false, ..KEPT }), None, "the host is gone, the lobby is not yet");
        assert_eq!(release(View { lobby: Lobby::Host, ..KEPT }), None);
    }

    #[test]
    fn home_with_no_load_opens() {
        assert_eq!(release(HOME), Some(Release::Home));
        assert_eq!(release(View { lobby: Lobby::Host, protocol: 6, partner: true, ..HOME }), Some(Release::Home));
        assert_eq!(release(View { switching: true, ..HOME }), None, "the leave in place ends it itself");
        assert_eq!(release(View { ceremony: true, ..HOME }), None);
    }

    #[test]
    fn title_return_and_loads_are_left_alone() {
        for v in [KEPT, HOME] {
            assert_eq!(release(View { loading: true, ..v }), None);
            assert_eq!(release(View { word: v.word | HOME_TITLE, ..v }), None);
            assert_eq!(release(View { word: v.word | HOME_ERROR_TITLE, ..v }), None);
        }
    }

    #[test]
    fn the_home_word_keeps_only_the_title_bit() {
        assert_eq!(home_bits(0x1 | 0x2 | 0x4 | 0x8 | 0x200 | 0x400 | 0xA000 | 0x1_0000), 0);
        assert_eq!(home_bits(0x801), 0x800);
        assert_eq!(home_bits(0x1001), 0x1000, "the network error's title return");
        assert_eq!(home_bits(0xA1), 0xA0, "and a player sitting at a grace stays seated");
    }

    #[test]
    fn a_join_in_place_drops_only_the_leave() {
        assert_eq!(joined_bits(0x203), 0);
        assert_eq!(joined_bits(0x0AA3), 0x08A0);
        assert_eq!(joined_bits(0x1_A5FC), 0x1_A5FC & !0x200);
    }

    #[test]
    fn only_the_role_reward_of_a_guest_is_vetoed() {
        assert!(role_reward_vetoed(true, 0x5F_046E));
        assert!(!role_reward_vetoed(false, 0x5F_046E), "the host's role has no lot, and nothing is taken from it");
        assert!(!role_reward_vetoed(true, 0x56_DFED), "an event script's award");
        assert!(!role_reward_vetoed(true, 0xEA_A689), "an NPC's gift");
    }
}
