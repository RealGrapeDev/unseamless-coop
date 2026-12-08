//! A guest always gets back in (docs/plans/2026-12-08/02-rejoin-after-a-boss-kill-and-travel-drops.md, PORT item 144):
//! the pure decisions of the boss kill's "closed to joiners" mark, the host's kicks and their automatic world reopen, and
//! the guest's wait after a refused rejoin. The game parts are in the coop crate (`boss_clear.rs`, `session_probe.rs`,
//! `features/auto_session.rs`).
//!
//! Static analysis of 2.7.2.0 (read-only, in our own words):
//! - every boss kill's `BlockClear2` calls, through a Lua thunk and one jump, the session manager's "close to joiners"
//!   function: it sets the manager's byte +0x18 and asks KickMember for every player entry whose byte +0xEA is set;
//! - the roster add writes +0xEA = 1 in its slot set-up for every player it adds, and the session's update clears it once
//!   that player's character is in the world (states 6-7): +0xEA marks a player still arriving. Build 24 live: no kick
//!   step ran at either boss kill with the guest present, so a present guest is never one of them;
//! - the roster add on a host (lobby state 3) kicks the new player when +0x250 or +0x18 is set, after a failed owner-map
//!   add, or after the summon-limit checks; every kick branch skips the slot set-up. +0x18 is cleared only when the session
//!   itself is gone, so a kept session stayed closed after a kill until the owner closed and opened the world.

/// The return addresses (rvas) after the calls of KickMember (`0x1423FA3D0`, the network manager's slot +0x20): the
/// roster add's four kick branches and the "close to joiners" function's kick-all.
pub const KICK_RET_OWNER_MAP: u32 = 0xCB_616A;
pub const KICK_RET_FLAG_250: u32 = 0xCB_62D0;
pub const KICK_RET_FLAG_18: u32 = 0xCB_630C;
pub const KICK_RET_OTHER: u32 = 0xCB_64A9;
pub const KICK_RET_KICK_ALL: u32 = 0xCB_1739;
/// Every charted KickMember return site, in the order above.
pub const KICK_RETURN_SITES: [u32; 5] = [KICK_RET_OWNER_MAP, KICK_RET_FLAG_250, KICK_RET_FLAG_18, KICK_RET_OTHER, KICK_RET_KICK_ALL];

/// The leave a guest's game asks when the host's game kicks it (message kind 6, the member's leave).
pub const REFUSED_CODE: u32 = 0x8104_0007;
/// A kick this soon after "joined" is the host session refusing the rejoin.
pub const REFUSED_WITHIN_MS: u64 = 2_000;
/// A refused guest waits at most this long for the host's world to open again.
pub const REOPEN_WAIT_MS: u64 = 20_000;
/// A kick of the partner is acted on only this long after it.
pub const KICK_PENDING_MS: u64 = 60_000;
/// Two automatic reopens are at least this far apart.
pub const REOPEN_GAP_MS: u64 = 30_000;

/// The value to put back into the session manager's +0x18 after the boss kill's "close to joiners" ran (pure): its value
/// before the call, only on the host of a session the mod keeps, and only when the call changed it. `None`: leave it.
pub fn restore_joinable(host: bool, kept: bool, before: u8, after: u8) -> Option<u8> {
    (host && kept && after != before).then_some(before)
}

/// Whether the boss kill's "close to joiners" is skipped whole (pure): on the host of a kept session while a player is
/// still arriving (`arriving`: entries with +0xEA set that are not this game's own), whom it would kick. A kept session
/// with nobody arriving runs it and gets +0x18 back ([`restore_joinable`]).
pub fn skip_close(host: bool, kept: bool, arriving: usize) -> bool {
    host && kept && arriving > 0
}

/// Which branch called KickMember, by its return address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KickBranch {
    /// The roster add: the owner-map add failed.
    OwnerMap,
    /// The roster add: the session manager's +0x250 is set.
    Flag250,
    /// The roster add: +0x18 ("closed to joiners") is set.
    Flag18,
    /// The roster add: the summon-limit checks said no.
    Other,
    /// The boss kill's kick of every arriving player.
    KickAll,
    /// Any other caller (the game's KickPlayer paths).
    KickPlayer,
}

impl KickBranch {
    /// Its words in the log.
    pub fn name(self) -> &'static str {
        match self {
            KickBranch::OwnerMap => "the roster add (owner map)",
            KickBranch::Flag250 => "the roster add (+0x250)",
            KickBranch::Flag18 => "the roster add (+0x18, closed to joiners)",
            KickBranch::Other => "the roster add (limit checks)",
            KickBranch::KickAll => "the boss kill's kick-all",
            KickBranch::KickPlayer => "a KickPlayer caller",
        }
    }

    /// One of the roster add's branches (a rejoin refused as it arrived).
    pub fn roster_add(self) -> bool {
        matches!(self, KickBranch::OwnerMap | KickBranch::Flag250 | KickBranch::Flag18 | KickBranch::Other)
    }
}

/// The branch of a KickMember call returning to `ret_rva` (pure).
pub fn kick_branch(ret_rva: u32) -> KickBranch {
    match ret_rva {
        KICK_RET_OWNER_MAP => KickBranch::OwnerMap,
        KICK_RET_FLAG_250 => KickBranch::Flag250,
        KICK_RET_FLAG_18 => KickBranch::Flag18,
        KICK_RET_OTHER => KickBranch::Other,
        KICK_RET_KICK_ALL => KickBranch::KickAll,
        _ => KickBranch::KickPlayer,
    }
}

/// Whether the host reopens its world now for a partner its game kicked (pure): a kick of the linked partner, this game
/// alone in its session, and no load, cutscene, warp or map exit running.
pub fn reopen_due(kicked_partner: bool, alone: bool, loading: bool, cutscene: bool, warp: bool) -> bool {
    kicked_partner && alone && !loading && !cutscene && !warp
}

/// Whether a guest's leave with `code`, `ms_after_joined` after its game joined the host's session, is the host session
/// refusing it (pure): the kick's leave 0x81040007 within 2 s. Such a try is not counted as a failed try.
pub fn refused_after_join(code: u32, ms_after_joined: u64) -> bool {
    code == REFUSED_CODE && ms_after_joined <= REFUSED_WITHIN_MS
}

/// Whether a refused guest's wait for the reopen is over (pure): the host published a new game session (`changed`, see
/// [`reopen_seen`]), or it waited [`REOPEN_WAIT_MS`].
pub fn reopen_wait_over(changed: bool, waited_ms: u64) -> bool {
    changed || waited_ms >= REOPEN_WAIT_MS
}

/// Whether a kick of the partner `age_ms` ago is still acted on, and the last reopen (`last_reopen_ms_ago`, None: none
/// yet) leaves room for another (pure).
pub fn kick_still_due(age_ms: u64, last_reopen_ms_ago: Option<u64>) -> bool {
    age_ms <= KICK_PENDING_MS && last_reopen_ms_ago.is_none_or(|ago| ago >= REOPEN_GAP_MS)
}

/// Whether a pending kick is let go because a player came back into the host's session (pure): the host was seen alone
/// since the kick (`seen_alone`: the kicked rejoin's own entry is gone) and is not alone now. A reopen then would tear
/// down the session the partner just rejoined (review of spec 02).
pub fn partner_back(seen_alone: bool, alone: bool) -> bool {
    seen_alone && !alone
}

/// Whether the refused guest's wait sees the host's reopen (pure): a new game session published (not 0, not the one
/// the refused try joined). The reopen count alone is not enough: the host bumps it before its old session has ended,
/// so the same lobby pass can still carry the old session's id (review of spec 02).
pub fn reopen_seen(game_before: u64, game_now: u64) -> bool {
    game_now != 0 && game_now != game_before
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_flag_is_restored_only_for_a_kept_host_session() {
        assert_eq!(restore_joinable(true, true, 0, 1), Some(0), "the kill closed a kept host session: opened again");
        assert_eq!(restore_joinable(true, false, 0, 1), None, "a session the mod does not keep ends as in vanilla");
        assert_eq!(restore_joinable(false, true, 0, 1), None, "a guest's or a single player's game is untouched");
        assert_eq!(restore_joinable(false, false, 0, 1), None);
        assert_eq!(restore_joinable(true, true, 0, 0), None, "nothing changed: nothing written");
        assert_eq!(restore_joinable(true, true, 1, 1), None);
        // A player still arriving is never kicked from a kept session: the call is skipped whole.
        assert!(skip_close(true, true, 1));
        assert!(!skip_close(true, true, 0), "nobody arriving: run it and restore +0x18");
        assert!(!skip_close(false, true, 2));
        assert!(!skip_close(true, false, 2));
    }

    #[test]
    fn kick_branch_by_return_site() {
        assert_eq!(kick_branch(0xCB_616A), KickBranch::OwnerMap);
        assert_eq!(kick_branch(0xCB_62D0), KickBranch::Flag250);
        assert_eq!(kick_branch(0xCB_630C), KickBranch::Flag18);
        assert_eq!(kick_branch(0xCB_64A9), KickBranch::Other);
        assert_eq!(kick_branch(0xCB_1739), KickBranch::KickAll);
        assert_eq!(kick_branch(0x5D_6421), KickBranch::KickPlayer);
        assert_eq!(kick_branch(0), KickBranch::KickPlayer);
        for site in KICK_RETURN_SITES {
            assert_ne!(kick_branch(site), KickBranch::KickPlayer);
        }
        let roster: Vec<bool> = KICK_RETURN_SITES.iter().map(|s| kick_branch(*s).roster_add()).collect();
        assert_eq!(roster, [true, true, true, true, false], "the kick-all is not a refused rejoin");
        assert!(!KickBranch::KickPlayer.roster_add());
        assert_eq!(KickBranch::Flag18.name(), "the roster add (+0x18, closed to joiners)");
    }

    #[test]
    fn reopen_only_when_quiet() {
        assert!(reopen_due(true, true, false, false, false));
        assert!(!reopen_due(false, true, false, false, false), "nobody of ours was kicked");
        assert!(!reopen_due(true, false, false, false, false), "another player is in the session");
        assert!(!reopen_due(true, true, true, false, false), "a load");
        assert!(!reopen_due(true, true, false, true, false), "a cutscene");
        assert!(!reopen_due(true, true, false, false, true), "a warp or a map exit");
        assert!(kick_still_due(0, None));
        assert!(kick_still_due(KICK_PENDING_MS, Some(REOPEN_GAP_MS)));
        assert!(!kick_still_due(KICK_PENDING_MS + 1, None), "an old kick is let go");
        assert!(!kick_still_due(10, Some(REOPEN_GAP_MS - 1)), "two reopens at least 30 s apart");
        // The partner back in the session (a retry joined after a kick during a load): no reopen.
        assert!(partner_back(true, false));
        assert!(!partner_back(true, true), "still alone: the reopen may come");
        assert!(!partner_back(false, false), "the kicked entry has not gone yet");
        assert!(!partner_back(false, true));
    }

    #[test]
    fn only_a_new_game_session_ends_the_wait_for_the_reopen() {
        assert!(reopen_seen(0x10, 0x11));
        assert!(reopen_seen(0, 0x11), "the old session was already withdrawn");
        assert!(!reopen_seen(0x10, 0x10), "the host bumped its count, its old session still published");
        assert!(!reopen_seen(0x10, 0), "withdrawn is not yet reopened");
    }

    #[test]
    fn a_refusal_within_2_s_of_joined_is_not_a_failed_try() {
        // Build 24 live: "joined" at 08:21:35.637, the kick's leave 0x81040007 at 35.796 (159 ms).
        assert!(refused_after_join(0x8104_0007, 159));
        assert!(refused_after_join(0x8104_0007, 0));
        assert!(refused_after_join(0x8104_0007, REFUSED_WITHIN_MS));
        assert!(!refused_after_join(0x8104_0007, REFUSED_WITHIN_MS + 1), "a leave later in the session is a drop");
        assert!(!refused_after_join(0x8104_0006, 159), "the timeout leave is a drop, not a refusal");
        assert!(!refused_after_join(0x8102_0004, 159));
        // Its wait: a new count or session, or 20 s.
        assert!(reopen_wait_over(true, 0));
        assert!(!reopen_wait_over(false, REOPEN_WAIT_MS - 1));
        assert!(reopen_wait_over(false, REOPEN_WAIT_MS));
    }
}
