//! What one co-op session may send at once (docs/plans/2026-12-28/01, PORT item 186): pure rules, no game access.
//!
//! The game's network library hands messages from the game thread to its network thread in 128-byte chunks. A partner
//! may have 256 of them in flight; at the next reliable message the game closes that partner's connection. A world
//! reset sends about 330 at once. The game's session settings carry the chunks a partner may have ([`Settings::limit`]),
//! the shared pool behind them ([`Settings::pool`], 256 for every slot of the session: it has no spare) and the receive
//! pool of each connection ([`Settings::recv`]). [`plan`] enlarges them where the settings are built, before the session
//! allocates anything, when the game's fixed network heap has the room.

/// Bytes of one chunk, the chunks a partner may have in flight in the game, and the slots its settings can ask for.
pub const CHUNK: u32 = 128;
pub const GAME_LIMIT: u32 = 256;
pub const SLOTS_MAX: u32 = 16;
/// The most chunks in flight to one partner. Under the receiver's own pool ([`RECV_GAME`]), so a whole burst fits there
/// even when the partner runs an older build.
pub const LIMIT_MAX: u32 = 1536;
/// The most chunks in the shared pool: its block stays under 1 MiB (the network heap takes larger blocks another way).
pub const POOL_MAX: u32 = 6144;
/// Chunks in a connection's receive pool: the game's, and the larger one.
pub const RECV_GAME: u32 = 2048;
pub const RECV_LARGE: u32 = 4096;

/// Bytes a chunk takes in the pools: the chunk with its 24-byte header, its free-list entry, and (send) its queue entry.
const RECV_CHUNK_BYTES: u64 = CHUNK as u64 + 24 + 16;
const SEND_CHUNK_BYTES: u64 = RECV_CHUNK_BYTES + 16;
/// The game's own session: at most this much for each slot (receive pool, two 256 KiB rings, the connection objects)
/// and for the session itself; and what must be left over after it and the larger pools.
const OWN_SLOT_BYTES: u64 = 0x14_0000;
const OWN_SESSION_BYTES: u64 = 0x8_0000;
const KEEP_BYTES: u64 = 0x10_0000;

/// How long after a world reset the network thread keeps its short tick, and the peak is watched.
pub const RESET_FAST_MS: u64 = 3_000;
pub const RESET_PEAK_MS: u64 = 2_000;

/// The numbers of the game's session settings this module reads.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Settings {
    /// The connections of the session (the player limit less one).
    pub slots: u32,
    pub chunk: u32,
    pub pool: u32,
    pub limit: u32,
    pub recv_chunk: u32,
    pub recv: u32,
}

impl Settings {
    /// Whether the send numbers are the ones the game writes.
    pub fn send_known(&self) -> bool {
        (1..=SLOTS_MAX).contains(&self.slots)
            && self.chunk == CHUNK
            && self.limit == GAME_LIMIT
            && self.pool == self.slots * GAME_LIMIT
    }

    /// Whether the receive numbers are the ones the game writes.
    pub fn recv_known(&self) -> bool {
        (1..=SLOTS_MAX).contains(&self.slots) && self.recv_chunk == CHUNK && self.recv == RECV_GAME
    }
}

/// What a session gets.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Plan {
    pub pool: u32,
    pub limit: u32,
    pub recv: u32,
}

/// The chunks each partner may have in flight, for a session of `slots` connections with a full-size pool. Every slot at
/// its limit together stays within [`POOL_MAX`]: a partner that takes nothing cannot use up another one's share.
pub fn budget(slots: u32) -> u32 {
    (POOL_MAX / slots.max(1)).clamp(GAME_LIMIT, LIMIT_MAX)
}

/// The chunks one message of `len` bytes takes, with its header of `header` bytes (the library's own count).
pub fn chunks(len: u32, header: u32, chunk: u32) -> u32 {
    if chunk == 0 {
        return 0;
    }
    len.saturating_add(header).saturating_sub(1) / chunk + 1
}

/// The settings for a new session. `largest` is the largest free block of the network heap (None: not readable). The
/// pools grow only when that one block holds the game's whole session, the growth, and [`KEEP_BYTES`]; the send pool
/// comes first. Without that room the send limit alone grows, inside the pool the game makes anyway: one partner may take
/// half of it, the other half stays for the rest. Numbers that are not the game's own are left alone.
pub fn plan(s: Settings, largest: Option<u64>, send_on: bool, recv_on: bool) -> Plan {
    let mut out = Plan { pool: s.pool, limit: s.limit, recv: s.recv };
    let own = OWN_SESSION_BYTES + u64::from(s.slots) * OWN_SLOT_BYTES + KEEP_BYTES;
    let mut room = largest.unwrap_or(0).saturating_sub(own);
    if send_on && s.send_known() {
        let limit = budget(s.slots);
        let pool = limit * s.slots;
        let cost = u64::from(pool - s.pool) * SEND_CHUNK_BYTES;
        if cost <= room {
            room -= cost;
            (out.pool, out.limit) = (pool, limit);
        } else {
            out.limit = (s.pool / 2).clamp(GAME_LIMIT, LIMIT_MAX);
        }
    }
    if recv_on && s.recv_known() && u64::from(s.slots * (RECV_LARGE - RECV_GAME)) * RECV_CHUNK_BYTES <= room {
        out.recv = RECV_LARGE;
    }
    out
}

/// Whether a world reset `since_ms` ago still wants the short network tick.
pub fn reset_window(since_ms: Option<u64>) -> bool {
    since_ms.is_some_and(|ms| ms < RESET_FAST_MS)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAP: Option<u64> = Some(0xF0_0000);
    /// The chunks of the largest world reset burst in the logs.
    const BURST: u32 = 330;

    fn game(slots: u32) -> Settings {
        Settings { slots, chunk: CHUNK, pool: slots * GAME_LIMIT, limit: GAME_LIMIT, recv_chunk: CHUNK, recv: RECV_GAME }
    }

    #[test]
    fn all_partners_together_stay_under_the_pool() {
        for slots in 1..=SLOTS_MAX {
            for largest in [None, Some(0), HEAP, Some(u64::MAX)] {
                let p = plan(game(slots), largest, true, true);
                if p.pool != game(slots).pool {
                    assert!(p.limit * slots <= p.pool, "{slots} slots");
                }
                assert!(p.pool <= POOL_MAX && p.pool >= game(slots).pool);
                // One stuck partner always leaves the others at least the half of the pool.
                assert!(slots == 1 || p.limit * 2 <= p.pool, "{slots} slots, {largest:?}");
            }
        }
        assert_eq!(plan(game(5), HEAP, true, true), Plan { pool: 6140, limit: 1228, recv: RECV_LARGE });
    }

    #[test]
    fn never_under_the_games_own_limit() {
        for slots in 0..=64 {
            assert!((GAME_LIMIT..=LIMIT_MAX).contains(&budget(slots)));
        }
        for slots in 1..=SLOTS_MAX {
            assert!(plan(game(slots), None, true, true).limit >= GAME_LIMIT);
        }
    }

    #[test]
    fn a_330_chunk_burst_passes_for_1_to_5_partners_and_fails_at_256() {
        const { assert!(BURST > GAME_LIMIT) };
        for slots in 1..=SLOTS_MAX {
            assert!(plan(game(slots), Some(u64::MAX), true, false).limit >= BURST, "{slots} slots");
        }
        // The session of the logs (6 players: 5 slots): with room, a burst to all five at once fits; without it, one to
        // each of three partners.
        let full = plan(game(5), HEAP, true, true);
        assert!(full.limit >= 3 * BURST && full.pool >= 5 * BURST);
        let tight = plan(game(5), None, true, true);
        assert_eq!(tight, Plan { pool: 1280, limit: 640, recv: RECV_GAME });
        assert!(tight.limit >= BURST && tight.pool >= 3 * BURST);
    }

    #[test]
    fn a_burst_fits_the_receivers_own_pool() {
        const { assert!(LIMIT_MAX < RECV_GAME) };
    }

    #[test]
    fn the_pools_grow_only_with_room_in_the_heap() {
        // The send pool first; the receive pool only when the room left holds it for every slot.
        let own = OWN_SESSION_BYTES + 5 * OWN_SLOT_BYTES + KEEP_BYTES;
        let send = u64::from(6140u32 - 1280) * SEND_CHUNK_BYTES;
        let recv = 5 * 2048 * RECV_CHUNK_BYTES;
        assert_eq!(plan(game(5), Some(own + send - 1), true, false).pool, 1280);
        assert_eq!(plan(game(5), Some(own + send), true, true), Plan { pool: 6140, limit: 1228, recv: RECV_GAME });
        assert_eq!(plan(game(5), Some(own + send + recv), true, true).recv, RECV_LARGE);
        assert_eq!(plan(game(5), Some(own + recv), false, true), Plan { pool: 1280, limit: 256, recv: RECV_LARGE });
        // No block reaches the size the heap takes another way.
        const { assert!((POOL_MAX as u64) * (CHUNK as u64 + 24) < 0x10_0000) };
        const { assert!((RECV_LARGE as u64) * (CHUNK as u64 + 24) < 0x10_0000) };
    }

    #[test]
    fn foreign_values_are_left_alone() {
        let same = |s: Settings| plan(s, HEAP, true, true) == Plan { pool: s.pool, limit: s.limit, recv: s.recv };
        assert!(same(Settings { limit: 300, recv: 8192, ..game(5) }));
        assert!(same(Settings { chunk: 64, recv_chunk: 64, ..game(5) }));
        assert!(same(Settings { slots: 0, pool: 0, ..game(5) }));
        assert!(same(Settings { slots: u32::MAX, ..game(5) }));
        // One foreign part leaves the other one to its own rule; both switches off change nothing.
        assert_eq!(plan(Settings { pool: 4096, ..game(5) }, HEAP, true, true), Plan { pool: 4096, limit: 256, recv: RECV_LARGE });
        assert_eq!(plan(game(5), HEAP, false, false), Plan { pool: 1280, limit: 256, recv: RECV_GAME });
    }

    #[test]
    fn a_message_takes_the_librarys_chunks() {
        assert_eq!(chunks(1, 1, 128), 1);
        assert_eq!(chunks(127, 1, 128), 1);
        assert_eq!(chunks(128, 1, 128), 2);
        assert_eq!(chunks(119, 10, 128), 2);
        assert_eq!(chunks(2080, 1, 128), 17);
        assert_eq!(chunks(5, 1, 0), 0);
        assert_eq!(chunks(u32::MAX, 10, 128), u32::MAX / 128 + 1);
    }

    #[test]
    fn the_reset_window_is_three_seconds() {
        assert!(!reset_window(None));
        assert!(reset_window(Some(0)));
        assert!(reset_window(Some(2_999)));
        assert!(!reset_window(Some(3_000)));
    }
}
