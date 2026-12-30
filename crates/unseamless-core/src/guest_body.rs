//! The guest's body, spirits and runes by the rules of the world's owner
//! (docs/plans/2026-12-28/14-the-guests-body-follows-the-hosts-rules.md, PORT item 200): the pure part behind the cdylib's
//! guest_body.rs.

/// The character type of a co-op helper: a joined guest until its own first death.
pub const HELPER_TYPE: u32 = 1;
/// The team the game gives that type ([`helper_team`]) and the team of the world's owner (type 0).
pub const HELPER_TEAM: u8 = 2;
pub const OWNER_TEAM: u8 = 1;

/// The team of a player character (pure): a helper on the helpers' team is on the owner's. In the game's relation table the two
/// teams differ towards teams 25 to 28 and 46 only (hostile and friendly NPCs): enemy or friend for the owner, nobody for a
/// helper, so a guest neither hit such an enemy nor was hit by it. Helpers and owner are friends either way. Every other type,
/// and a helper whose role gives it another team, keeps the game's.
pub fn helper_team(chr_type: u32, team: u8) -> u8 {
    if chr_type == HELPER_TYPE && team == HELPER_TEAM { OWNER_TEAM } else { team }
}

/// Whether a script does nothing but move this player's own lost runes out of a closed arena (2003[35]), apart from reading the
/// world (`read_only`: the instruction banks that only read). It is each player's own business, whatever world it is in
/// (19002682: the Elden Beast's arena, which asks for the owner first).
pub fn moves_lost_runes_only(ids: &[(u32, u32)], read_only: &[u32]) -> bool {
    ids.contains(&(2003, 35)) && ids.iter().all(|i| *i == (2003, 35) || read_only.contains(&i.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_helper_is_on_the_owners_team() {
        assert_eq!(helper_team(1, 2), 1);
        // The owner, invaders, NPC helpers (17, 19 share the helpers' team), a duelist.
        for (chr_type, team) in [(0, 1), (2, 16), (13, 16), (17, 2), (19, 2), (5, 6)] {
            assert_eq!(helper_team(chr_type, team), team, "type {chr_type}");
        }
        // A helper whose row gives another team (RoleParam 30001: 31), or the arena's 29.
        assert_eq!(helper_team(1, 31), 31);
        assert_eq!(helper_team(1, 29), 29);
    }

    #[test]
    fn only_a_script_that_moves_lost_runes_is_each_players_own() {
        const READ_ONLY: [u32; 11] = [0, 1, 3, 4, 5, 1000, 1001, 1003, 1004, 1005, 1014];
        // 19002682: "end if not my world", "end if flag 121 is off", the move.
        assert!(moves_lost_runes_only(&[(1003, 14), (1003, 2), (2003, 35)], &READ_ONLY));
        // Rennala's step moves runes among much else.
        assert!(!moves_lost_runes_only(&[(1003, 14), (2003, 35), (2003, 66)], &READ_ONLY));
        assert!(!moves_lost_runes_only(&[(1003, 14)], &READ_ONLY));
        assert!(!moves_lost_runes_only(&[], &READ_ONLY));
    }
}
