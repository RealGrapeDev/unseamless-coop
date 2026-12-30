//! A map's temporary event flags live and end with the map, on a guest as in single player: the pure decisions behind the
//! cdylib's `temp_life.rs` (docs/plans/2026-12-28/03-temporary-flags-end-when-their-map-is-left.md, PORT item 188, live
//! switch `temp_flags_follow_map`).
//!
//! Static analysis of 2.7.2.0 (addresses and numbers only). A map flag whose thousands digit is 2, 3 or 5 is temporary:
//! the game zeroes a block's three groups when the block unloads (`0x1405FCC80` -> `0x1405D2F40`) and every one of them at
//! a load, before the scripts start (`0x1406205B0` -> `0x1405D2E90`). Both do nothing while the flag manager's +0x7C is
//! set, and the mode switch into another player's world sets it: a guest never ended one. In the original game a guest never
//! leaves the host's map; here it travels, loads and stands in other maps than the host.

/// The temporary groups' digits (`0x1405D2E90` and `0x1405D2F40` name the same three).
pub const TEMP_DIGITS: [u32; 3] = [2, 3, 5];
/// The temporary digits a guest reads from its view of the host's world (per-world buffers); digit 3 stays in the own
/// array in every flag world mode.
pub const VIEW_DIGITS: [u32; 2] = [2, 5];

/// Whether an event flag is a map's temporary flag.
pub fn is_temp(id: u32) -> bool {
    id >= 10_000_000 && TEMP_DIGITS.contains(&(id / 1000 % 10))
}

/// The map a flag belongs to, as a block id: eight digits `AABB####` -> `mAA_BB` (`0xAABB0000`), `10XXZZ####` ->
/// `m60_XX_ZZ`, `20XXZZ####` -> `m61_XX_ZZ`. None for anything else (areas 50 and up have no eight-digit map flags; a
/// grid number of 99 names no tile).
pub fn block_of(id: u32) -> Option<u32> {
    let head = id / 10_000;
    match id {
        10_000_000..=49_999_999 => Some((head / 100) << 24 | (head % 100) << 16),
        1_000_000_000..=1_099_999_999 => tile(60, head - 100_000),
        2_000_000_000..=2_099_999_999 => tile(61, head - 200_000),
        _ => None,
    }
}

fn tile(area: u32, grid: u32) -> Option<u32> {
    let (x, z) = (grid / 100, grid % 100);
    (x != 99 && z != 99).then_some(area << 24 | x << 16 | z << 8)
}

/// The map a loaded block is, in [`block_of`]'s form (pure): a legacy map's sub-blocks and an open-world tile's variants
/// (`_10`) are the same map. None for the larger open-world tiles (low digit 1 or 2: no script runs in them, their flags
/// are the small tiles') and for areas without map flags.
pub fn map_of(block: u32) -> Option<u32> {
    match block >> 24 {
        10..=49 => Some(block & 0xFFFF_0000),
        60 | 61 if block & 0xF == 0 => Some(block & 0xFFFF_FF00),
        _ => None,
    }
}

/// The maps of a loaded block list, sorted, each once.
pub fn maps_of(blocks: &[u32]) -> Vec<u32> {
    let mut maps: Vec<u32> = blocks.iter().filter_map(|b| map_of(*b)).collect();
    maps.sort_unstable();
    maps.dedup();
    maps
}

/// The flag group of `map` (in [`block_of`]'s form) with this digit (the game's own number, `0x1405CC180`).
pub fn group_of_map(map: u32, digit: u32) -> u32 {
    let (area, b, c) = (map >> 24, (map >> 16) & 0xFF, (map >> 8) & 0xFF);
    match area {
        60 | 61 => crate::world_mirror::group_of(area - 59, 0, b, c, digit),
        _ => crate::world_mirror::group_of(0, 0, area, b, digit),
    }
}

/// The groups a guest asks the host for when these maps load.
pub fn arrival_groups(maps: &[u32]) -> Vec<u32> {
    maps.iter().flat_map(|m| VIEW_DIGITS.map(|d| group_of_map(*m, d))).collect()
}

/// Whether a group is a map's temporary view group ([`arrival_groups`]): the host answers it, once, and never pushes it.
pub fn is_view_group(group: u32) -> bool {
    VIEW_DIGITS.contains(&(group % 10)) && block_of(group.saturating_mul(1000)).is_some()
}

/// Whether the host stands in `map` (pure): the same map, or in the open world a neighbouring tile of it (the host has
/// those loaded, and their own scripts set their flags while it walks beside them).
pub fn stands_in(host: u32, map: u32) -> bool {
    if host == map {
        return true;
    }
    let (area, at) = (map >> 24, |b: u32| ((b >> 16 & 0xFF) as i32, (b >> 8 & 0xFF) as i32));
    let ((hx, hz), (x, z)) = (at(host), at(map));
    matches!(area, 60 | 61) && host >> 24 == area && (hx - x).abs() <= 1 && (hz - z).abs() <= 1
}

/// What a set that came from the other game becomes here (pure). An "on" for a temporary flag of a map that is not loaded
/// here, while the host stands in that map, becomes off: in single player it would not be on either, and the flag comes
/// with the map when this game loads it. A set for a map the host is not in is one map's script preparing another: it is
/// applied, as is anything unknown (`loaded` empty: the list could not be read; `host` None).
pub fn received(id: u32, on: bool, loaded: &[u32], host: Option<u32>) -> bool {
    if !on || !is_temp(id) || loaded.is_empty() {
        return on;
    }
    match (block_of(id), host) {
        (Some(map), Some(host)) => loaded.contains(&map) || !stands_in(host, map),
        _ => true,
    }
}

/// The maps that left between two loaded lists (pure): only their flags are swept between loads.
pub fn left(before: &[u32], now: &[u32]) -> Vec<u32> {
    before.iter().copied().filter(|m| !now.contains(m)).collect()
}

/// The maps that arrived between two loaded lists (pure); at a load's end `before` is empty and all of them did.
pub fn arrived(before: &[u32], now: &[u32]) -> Vec<u32> {
    left(now, before)
}

/// The maps to sweep at this game's own load end (pure): every map with a temporary flag seen on that is not loaded.
pub fn unloaded(seen: &[u32], loaded: &[u32]) -> Vec<u32> {
    left(seen, loaded)
}

/// The maps to sweep when the host moved (pure): the ones it left (its own game ended their flags) and the ones it is in
/// now (their flags came before its new place was known here), as far as they were seen and are not loaded here.
pub fn host_moved(seen: &[u32], loaded: &[u32], from: Option<u32>, to: Option<u32>) -> Vec<u32> {
    let near = |m: u32| [from, to].into_iter().flatten().any(|h| stands_in(h, m));
    unloaded(seen, loaded).into_iter().filter(|m| near(*m)).collect()
}

/// One instruction of an event script: (bank, index, its first argument words).
pub type Ins = (u32, u32, Vec<u32>);

/// The flag of a "the player is in this map" event (pure): the whole script is "end if this is not my world, set one
/// temporary flag of the event's own map on, end". On a guest its first instruction ends it, so the guest stands in the map
/// with the flag off. A shape, not an id: in the 587 scripts only 11100790 (the Roundtable) has it.
pub fn presence_shape(ins: &[Ins], map: u32) -> Option<u32> {
    let [(1003, 14, _), (2003, 66 | 69, set), rest @ ..] = ins else { return None };
    let ends = matches!(rest, []) || matches!(rest, [(1000, 4, args)] if args.first().is_some_and(|a| a & 0xFF == 0));
    match set.as_slice() {
        [kind, flag, on, ..] if kind & 0xFF == 0 && on & 0xFF == 1 && ends && is_temp(*flag) && block_of(*flag) == Some(map) => {
            Some(*flag)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STORMVEIL: u32 = 0x0A00_0000;
    const TABLE: u32 = 0x0B0A_0000;
    const PRESENCE: u32 = 11_102_790;

    /// The live case, 2026-12-10: the host at the Table, the guest in Stormveil.
    #[test]
    fn an_on_flag_of_an_unloaded_map_the_host_is_in_is_refused() {
        assert!(!received(PRESENCE, true, &[STORMVEIL], Some(TABLE)));
        assert!(received(PRESENCE, true, &[STORMVEIL, TABLE], Some(TABLE)), "loaded here: as the game");
        assert!(!received(PRESENCE, false, &[STORMVEIL], Some(TABLE)), "an off is an off");
        assert!(received(11_100_790, true, &[STORMVEIL], Some(TABLE)), "digit 0 is no temporary flag");
        assert!(received(11_109_786, true, &[STORMVEIL], Some(TABLE)), "nor digit 9");
        // The open world: the host's tile and its neighbours.
        let far = [0x3C2A_2400];
        assert!(!received(1_050_392_800, true, &far, Some(0x3C32_2700)));
        assert!(!received(1_051_402_800, true, &far, Some(0x3C32_2700)), "the next tile, which the host has loaded too");
        assert!(received(1_052_392_800, true, &far, Some(0x3C32_2700)), "two tiles on");
    }

    #[test]
    fn a_cross_map_set_is_kept() {
        // m25_00's script sets a flag of m61_51_45 for the arrival there.
        assert!(received(2_051_452_602, true, &[STORMVEIL], Some(0x1900_0000)));
        assert!(received(31_002_701, true, &[STORMVEIL], Some(0x3C25_2A00)));
    }

    #[test]
    fn unknown_blocks_are_left_alone() {
        assert!(received(PRESENCE, true, &[], Some(TABLE)), "the loaded list could not be read");
        assert!(received(PRESENCE, true, &[STORMVEIL], None), "the host's place is not known");
        assert!(received(1_099_002_980, true, &[STORMVEIL], Some(TABLE)), "no tile 99");
        assert!(received(60_822, true, &[STORMVEIL], Some(TABLE)));
        assert_eq!(block_of(90_005_250), None);
    }

    #[test]
    fn only_blocks_that_left_are_swept_between_loads() {
        assert_eq!(left(&[STORMVEIL, TABLE], &[STORMVEIL]), vec![TABLE]);
        assert_eq!(left(&[STORMVEIL], &[STORMVEIL, TABLE]), Vec::<u32>::new());
        assert_eq!(arrived(&[STORMVEIL], &[STORMVEIL, TABLE]), vec![TABLE]);
        // A map that was never loaded here is not swept by a streaming step (a script prepared it) ...
        assert!(!left(&[STORMVEIL, TABLE], &[STORMVEIL]).contains(&0x1F00_0000));
        // ... but when the host goes there, or leaves it.
        let seen = [STORMVEIL, TABLE, 0x1F00_0000];
        assert_eq!(host_moved(&seen, &[STORMVEIL], Some(STORMVEIL), Some(TABLE)), vec![TABLE]);
        assert_eq!(host_moved(&seen, &[STORMVEIL], Some(TABLE), Some(STORMVEIL)), vec![TABLE]);
        assert_eq!(host_moved(&seen, &[STORMVEIL], None, None), Vec::<u32>::new());
    }

    #[test]
    fn a_load_clears_every_unloaded_block() {
        assert_eq!(unloaded(&[STORMVEIL, TABLE, 0x1F00_0000], &[STORMVEIL]), vec![TABLE, 0x1F00_0000]);
        assert_eq!(arrived(&[], &[STORMVEIL, TABLE]), vec![STORMVEIL, TABLE], "and everything loaded has arrived");
    }

    #[test]
    fn block_of_m10_m11_10_m60_m61_and_ten_digit_ids() {
        assert_eq!(block_of(10_002_806), Some(STORMVEIL));
        assert_eq!(block_of(PRESENCE), Some(TABLE));
        assert_eq!(block_of(1_042_362_800), Some(0x3C2A_2400));
        assert_eq!(block_of(2_051_452_602), Some(0x3D33_2D00));
        assert_eq!(block_of(3_042_362_800), None);
        assert_eq!(block_of(110_000_000), None);
        assert_eq!(block_of(9_999_999), None);
        // The loaded blocks' side: sub-blocks and variants are the map, the larger tiles are none.
        assert_eq!(map_of(0x0B0A_0000), Some(TABLE));
        assert_eq!(map_of(0x3C2C_3510), Some(0x3C2C_3500));
        assert_eq!(map_of(0x3C13_1201), None);
        assert_eq!(map_of(0x3C09_0902), None);
        assert_eq!(maps_of(&[0x3C2C_3510, STORMVEIL, 0x3C2C_3500, 0x3C09_0902]), vec![STORMVEIL, 0x3C2C_3500]);
        // The groups: a flag's id over 1000.
        for id in [10_002_806, PRESENCE, 1_042_362_800, 2_051_455_602] {
            assert_eq!(group_of_map(block_of(id).unwrap(), id / 1000 % 10), id / 1000, "{id}");
        }
        assert_eq!(arrival_groups(&[TABLE]), vec![11_102, 11_105]);
        assert!(is_view_group(11_102) && is_view_group(1_042_365));
        assert!(!is_view_group(11_103) && !is_view_group(11_109) && !is_view_group(2) && !is_view_group(4_294_967_292));
    }

    #[test]
    fn the_presence_shape_is_11100790s_and_not_10000762s() {
        let end = (1003, 14, vec![256]);
        let table = [end.clone(), (2003, 69, vec![0, PRESENCE, 1]), (1000, 4, vec![0])];
        assert_eq!(presence_shape(&table, TABLE), Some(PRESENCE));
        assert_eq!(presence_shape(&table, STORMVEIL), None, "a flag of another map");
        assert_eq!(presence_shape(&table[..2], TABLE), Some(PRESENCE), "the script's end is an end too");
        // 10000762: two more tests before it sets a flag that is not temporary.
        let other =
            [end.clone(), (1003, 2, vec![256, 11_109_528]), (3, 0, vec![256, 10_000_291]), (2003, 66, vec![0, 11_109_528, 1])];
        assert_eq!(presence_shape(&other, STORMVEIL), None);
        let set = |words: Vec<u32>, last: Ins| [end.clone(), (2003, 69, words), last];
        assert_eq!(presence_shape(&set(vec![0, PRESENCE, 0], (1000, 4, vec![0])), TABLE), None, "turned off");
        assert_eq!(presence_shape(&set(vec![0, PRESENCE, 1], (1000, 4, vec![1])), TABLE), None, "a restart, not an end");
        assert_eq!(presence_shape(&set(vec![0, 11_100_790, 1], (1000, 4, vec![0])), TABLE), None, "a lasting flag");
        assert_eq!(presence_shape(&[], TABLE), None);
    }
}
