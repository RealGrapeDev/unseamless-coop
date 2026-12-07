//! The creation-time wander-ghost test in a session: the pure decisions behind the cdylib's hook in `solo_rules.rs`
//! (docs/plans/2026-12-06/08-npc-ghost-look.md, live switch `npc_plain_look`).
//!
//! Static analysis of 2.7.2.0 (read-only; addresses and words only): the visitor test `0x140509C30` asks the shared
//! test `0x1409FA6D0`, which is true when this game is a Client (the session manager's lobby word +0xC reads 6), or when
//! a pseudo-multiplayer ceremony made this game an NPC host (`[[GameMan]+0xD90]+0x178` is not 0); its third term
//! (`0x14067B2B0`) always reads false. Its two callers, the character constructor (`0x1404CF2E1`) and a creation-data
//! path (`0x140404DC3`), give an NpcParam row with a wander-ghost phantom id (+0x240 > -1) or the change bit (+0x149 bit 7)
//! chr type 4 when the test is true. Chr type 4 takes the fixed team 5 instead of the row's team and the row's +0x240 as
//! its phantom look: Kale and Ranni look like ghosts on a session guest, while the host (lobby 3) makes them type 5.
//! In a session only the Client term is dropped: a guest creates them as the host does; a ceremony keeps its ghosts.
//!
//! Kept here so the rule is tested on the host; the cdylib only reads the two words and masks the answer.

/// The session manager's lobby word (+0xC) of a session guest: the test's "this game is a Client" term.
pub const LOBBY_CLIENT: u32 = 6;
/// Masked answers logged one by one; after them every [`LOG_EVERY`]th.
pub const LOG_FIRST: u32 = 20;
/// After the first [`LOG_FIRST`], every this many masked answers one line.
pub const LOG_EVERY: u32 = 1000;
/// The return address (rva) of the character constructor's call of the test (`0x1404CF2E1` + 5).
pub const CALLER_CONSTRUCTOR: usize = 0x4c_f2e6;
/// The return address (rva) of the creation-data path's call of the test (`0x140404DC3` + 5).
pub const CALLER_CREATION_DATA: usize = 0x40_4dc8;

/// The creation-time wander-ghost test's answer here (pure): the original's answer, except that in a session
/// (lobby word 6) with no NPC-host ceremony (PMI+0x178 == 0) and the switch on, a "yes" becomes "no". Any `None` read
/// (a null pointer on the way) -> the original answer.
pub fn wander_ghost_answer(original: bool, switch_on: bool, lobby: Option<u32>, npc_host: Option<u32>) -> bool {
    if !original || !switch_on {
        return original;
    }
    match (lobby, npc_host) {
        (Some(LOBBY_CLIENT), Some(0)) => false,
        _ => original,
    }
}

/// Which creation site asked, by the return address's rva: "constructor", "creation data" or "other".
pub fn caller_name(rva: usize) -> &'static str {
    match rva {
        CALLER_CONSTRUCTOR => "constructor",
        CALLER_CREATION_DATA => "creation data",
        _ => "other",
    }
}

/// What a masked answer was for, by the caller's NpcParam row. The test runs for every character the constructor
/// makes as chr type 5 (enemies and NPCs alike) before the row is looked at, so most masked answers change nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Masked {
    /// The row has a wander-ghost phantom id (+0x240 > -1) or the change bit (+0x149 >= 0x80): made solid here.
    Wander,
    /// The row has neither: the caller would not have made it a ghost anyway (counted, not logged).
    Plain,
    /// The row was not read (the creation-data path looks it up after the test, another caller, a landmark
    /// differed).
    Unread,
}

/// The kind of a masked answer from the row's (+0x240 wanderGhostPhantomId, +0x149) as the constructor tests them:
/// a signed compare with -1 and an unsigned compare with 0x80.
pub fn masked_kind(row: Option<(i32, u8)>) -> Masked {
    match row {
        Some((phantom, change)) if phantom > -1 || change >= 0x80 => Masked::Wander,
        Some(_) => Masked::Plain,
        None => Masked::Unread,
    }
}

/// Whether the `n`th masked answer (counted from 1) gets its line: the first [`LOG_FIRST`], then every
/// [`LOG_EVERY`]th.
pub fn log_masked(n: u32) -> bool {
    (1..=LOG_FIRST).contains(&n) || (n > LOG_FIRST && n.is_multiple_of(LOG_EVERY))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_guest_with_no_ceremony_creates_the_npc_solid() {
        assert!(!wander_ghost_answer(true, true, Some(6), Some(0)));
    }

    #[test]
    fn an_npc_host_ceremony_keeps_its_ghosts() {
        assert!(wander_ghost_answer(true, true, Some(6), Some(77)));
    }

    #[test]
    fn the_switch_off_keeps_the_games_answer() {
        assert!(wander_ghost_answer(true, false, Some(6), Some(0)));
        assert!(!wander_ghost_answer(false, false, Some(6), Some(0)));
    }

    #[test]
    fn only_the_client_lobby_word_is_masked() {
        // The host (lobby 3), no session (0) and every other word keep the game's answer.
        for lobby in [0, 1, 2, 3, 4, 5, 7, 8] {
            assert!(wander_ghost_answer(true, true, Some(lobby), Some(0)), "lobby {lobby}");
        }
    }

    #[test]
    fn a_no_stays_no() {
        for (switch_on, lobby, host) in [(true, Some(6), Some(0)), (true, Some(3), Some(0)), (false, None, None), (true, Some(6), Some(5))] {
            assert!(!wander_ghost_answer(false, switch_on, lobby, host));
        }
    }

    #[test]
    fn a_read_that_failed_keeps_the_games_answer() {
        assert!(wander_ghost_answer(true, true, None, Some(0)));
        assert!(wander_ghost_answer(true, true, Some(6), None));
        assert!(wander_ghost_answer(true, true, None, None));
    }

    #[test]
    fn the_two_creation_sites_are_named() {
        assert_eq!(caller_name(0x4c_f2e6), "constructor");
        assert_eq!(caller_name(0x40_4dc8), "creation data");
        assert_eq!(caller_name(0x4c_f2e1), "other");
        assert_eq!(caller_name(0), "other");
    }

    /// Review of spec 08: the test answers for every type-5 character, so only rows the answer changes are logged
    /// as made solid; an ordinary row is counted only, an unread one gets its own lines.
    #[test]
    fn only_a_wander_row_counts_as_made_solid() {
        assert_eq!(masked_kind(Some((900, 0))), Masked::Wander);
        assert_eq!(masked_kind(Some((0, 0))), Masked::Wander);
        assert_eq!(masked_kind(Some((-1, 0x80))), Masked::Wander);
        assert_eq!(masked_kind(Some((-1, 0xff))), Masked::Wander);
        assert_eq!(masked_kind(Some((-1, 0x7f))), Masked::Plain);
        assert_eq!(masked_kind(Some((-1, 0))), Masked::Plain);
        assert_eq!(masked_kind(Some((-5, 0x01))), Masked::Plain);
        assert_eq!(masked_kind(None), Masked::Unread);
    }

    #[test]
    fn the_first_twenty_then_every_thousandth_are_logged() {
        assert!(!log_masked(0));
        assert!((1..=20).all(log_masked));
        assert!(!log_masked(21));
        assert!(!log_masked(999));
        assert!(log_masked(1000));
        assert!(!log_masked(1001));
        assert!(log_masked(2000));
        assert!(log_masked(u32::MAX - u32::MAX % 1000));
    }
}
