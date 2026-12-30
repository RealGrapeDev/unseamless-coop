//! The game's table of map owners in a session of ours: which entries nobody needs any more, and which maps only a guest has.
//! The pure decisions behind the cdylib's `guest_alone.rs` (docs/plans/2026-12-28/11-a-map-only-the-guest-has-loaded.md, PORT
//! item 196, live switches `owner_table_release` and `guest_alone_watch`).
//!
//! Static analysis of 2.7.2.0: the host keeps one entry per map block (at most 128; past that a new map gets no owner), and a
//! list of the blocks each member has loaded. The game releases an entry when its owner unloads the block and nobody else has
//! it. Our host claims every entry, also of blocks it has left or never had, so for those that moment never comes.

/// An entry unused this long is released, and a map counts as the guest's alone after this long (ms).
pub const SETTLED_MS: u64 = 10_000;
/// Entries released in one pass at most (each is one small message to every member).
pub const PASS_MAX: usize = 8;
/// The table's room, and from how many entries on its size is said.
pub const ROOM: usize = 128;
pub const NEARLY_FULL: usize = 100;

/// The blocks each member has loaded, as the host's game keeps them: (id, blocks).
pub type Lists = [(u64, Vec<u32>)];

/// The entries nobody needs (pure): owned by this host (`me`) while neither this game (`loaded_here`) nor any member (the
/// host's own list included) has the block.
pub fn dead(owners: &[(u32, u64)], me: u64, loaded_here: &[u32], lists: &Lists) -> Vec<u32> {
    owners
        .iter()
        .filter(|(block, owner)| *owner == me && !loaded_here.contains(block) && !lists.iter().any(|(_, l)| l.contains(block)))
        .map(|(block, _)| *block)
        .collect()
}

/// The blocks only a guest has (pure), each once.
pub fn only_guest(lists: &Lists, me: u64, loaded_here: &[u32]) -> Vec<u32> {
    let here = |b: &u32| loaded_here.contains(b) || lists.iter().any(|(id, l)| *id == me && l.contains(b));
    let mut only: Vec<u32> = lists.iter().filter(|(id, _)| *id != me).flat_map(|(_, l)| l.iter().copied()).filter(|b| !here(b)).collect();
    only.sort_unstable();
    only.dedup();
    only
}

/// Since when each block of a changing list has been in it without a break.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Held(Vec<(u32, u64)>);

impl Held {
    /// The list as it is at `now` (ms): the blocks in it for [`SETTLED_MS`], the oldest first, each with its start.
    pub fn look(&mut self, list: &[u32], now: u64) -> Vec<(u32, u64)> {
        self.0.retain(|(b, _)| list.contains(b));
        for block in list {
            if !self.0.iter().any(|(b, _)| b == block) {
                self.0.push((*block, now));
            }
        }
        self.0.iter().copied().filter(|(_, since)| now.saturating_sub(*since) >= SETTLED_MS).collect()
    }

    /// A look that could not be made: every wait starts again.
    pub fn forget(&mut self) {
        self.0.clear();
    }
}

/// The entries one pass releases.
pub fn due(held: &mut Held, dead: &[u32], now: u64) -> Vec<u32> {
    held.look(dead, now).into_iter().take(PASS_MAX).map(|(b, _)| b).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOST: u64 = 1;
    const GUEST: u64 = 2;
    const STORMVEIL: u32 = 0x0A00_0000;
    const TABLE: u32 = 0x0B0A_0000;

    fn lists(host: &[u32], guest: &[u32]) -> Vec<(u64, Vec<u32>)> {
        vec![(HOST, host.to_vec()), (GUEST, guest.to_vec())]
    }

    #[test]
    fn a_block_nobody_has_is_released_after_10_s() {
        let owners = [(STORMVEIL, HOST), (TABLE, HOST)];
        let dead = dead(&owners, HOST, &[TABLE], &lists(&[TABLE], &[TABLE]));
        assert_eq!(dead, vec![STORMVEIL]);
        let mut held = Held::default();
        assert_eq!(due(&mut held, &dead, 1_000), Vec::<u32>::new());
        assert_eq!(due(&mut held, &dead, 10_999), Vec::<u32>::new());
        assert_eq!(due(&mut held, &dead, 11_000), vec![STORMVEIL]);
        // Somebody came back in between, or a look failed: the ten seconds start again.
        for gap in [|h: &mut Held| drop(h.look(&[], 5_000)), Held::forget] {
            let mut held = Held::default();
            due(&mut held, &dead, 1_000);
            gap(&mut held);
            due(&mut held, &dead, 6_000);
            assert_eq!(due(&mut held, &dead, 15_999), Vec::<u32>::new());
            assert_eq!(due(&mut held, &dead, 16_000), vec![STORMVEIL]);
        }
    }

    #[test]
    fn a_block_the_guest_still_has_is_kept() {
        assert_eq!(dead(&[(STORMVEIL, HOST)], HOST, &[TABLE], &lists(&[TABLE], &[STORMVEIL])), Vec::<u32>::new());
    }

    #[test]
    fn a_block_loaded_here_but_missing_in_the_list_is_kept() {
        assert_eq!(dead(&[(TABLE, HOST)], HOST, &[TABLE], &lists(&[], &[STORMVEIL])), Vec::<u32>::new());
        // And one this game is still loading: in its own list, not among the loaded ones yet.
        assert_eq!(dead(&[(TABLE, HOST)], HOST, &[], &lists(&[TABLE], &[STORMVEIL])), Vec::<u32>::new());
    }

    #[test]
    fn at_most_8_a_pass() {
        let dead: Vec<u32> = (0..20).collect();
        let mut held = Held::default();
        due(&mut held, &dead, 0);
        let first = due(&mut held, &dead, SETTLED_MS);
        assert_eq!(first, (0..8).collect::<Vec<u32>>());
        let left: Vec<u32> = dead.iter().copied().filter(|b| !first.contains(b)).collect();
        assert_eq!(due(&mut held, &left, SETTLED_MS + 1_000), (8..16).collect::<Vec<u32>>());
    }

    #[test]
    fn another_owners_entry_is_never_touched() {
        assert_eq!(dead(&[(STORMVEIL, GUEST), (TABLE, 0)], HOST, &[], &lists(&[], &[])), Vec::<u32>::new());
    }

    #[test]
    fn a_map_is_the_guests_alone_when_the_host_has_none_of_it() {
        assert_eq!(only_guest(&lists(&[TABLE], &[STORMVEIL, TABLE]), HOST, &[TABLE]), vec![STORMVEIL]);
        assert_eq!(only_guest(&lists(&[STORMVEIL], &[STORMVEIL]), HOST, &[]), Vec::<u32>::new(), "the host is loading it");
        let three = [(HOST, vec![]), (GUEST, vec![STORMVEIL]), (3, vec![STORMVEIL])];
        assert_eq!(only_guest(&three, HOST, &[TABLE]), vec![STORMVEIL], "two guests, one map");
    }
}
