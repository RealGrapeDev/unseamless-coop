//! The batch's one "nearby" rule (docs/plans/2026-12-08/04-boss-intro-by-the-walker.md decision 2, step 0; shared with
//! spec 09's grace banner). Owner: "close ish to the fog wall ... the same area chunk".
//!
//! A player is near an anchor when its map block is in the anchor's chunk (the same map block, or for open-world tiles of
//! areas 60 and 61, the same scale, the same tile or one of its eight neighbours) and its 3D distance to the anchor, both
//! positions in one frame (block-local inside one block; open-world tiles shifted by their grid offset, [`TILE_M`] a small
//! tile), is at most [`NEAR_M`]. The same chunk with an unreadable position is near (the vanilla scene, never a missing
//! one); not the same chunk is far.
//!
//! Map blocks are the game's packed ids `0xAABBCCDD`: area AA; on the open world BB the grid x, CC the grid z and DD the
//! scale (0 a small tile, 1 and 2 the larger ones, each twice the last), as `follow_host::grid` reads them.

/// The near distance (m). Ships fixed (no switch); the lines log every distance so the next build can calibrate it.
pub const NEAR_M: f32 = 50.0;
/// One small open-world tile (m); a scale-n tile is `TILE_M << n`.
pub const TILE_M: f32 = 256.0;

/// An open-world tile: (area, scale, grid x, grid z), or None for any other block.
fn tile(block: u32) -> Option<(u32, u32, i32, i32)> {
    let area = block >> 24;
    let scale = block & 0xff;
    ((area == 60 || area == 61) && scale <= 2).then_some((area, scale, ((block >> 16) & 0xff) as i32, ((block >> 8) & 0xff) as i32))
}

/// Whether two blocks are one chunk: the same block, or open-world tiles of one area and one scale whose grid x and z
/// each differ by at most one.
pub fn same_chunk(a: u32, b: u32) -> bool {
    if a == b {
        return true;
    }
    match (tile(a), tile(b)) {
        (Some((aa, sa, xa, za)), Some((ab, sb, xb, zb))) => aa == ab && sa == sb && (xa - xb).abs() <= 1 && (za - zb).abs() <= 1,
        _ => false,
    }
}

/// Whether two blocks are one place for a copy's block (docs/plans/2026-12-09b/03 decision 1, PORT item 172): one chunk
/// ([`same_chunk`]), or open-world tiles of one area at different scales where the larger tile holds the smaller one or
/// one of its neighbours (a copy's `ChrIns.block_id` in the open world can hold the large-tile id, `0x3C0A0902` for the
/// small tile `0x3C2A2500`: the small grid shifted right by the scale difference is the large grid). Legacy dungeons and
/// other maps: the same block only.
pub fn same_place(a: u32, b: u32) -> bool {
    if same_chunk(a, b) {
        return true;
    }
    match (tile(a), tile(b)) {
        (Some((aa, sa, xa, za)), Some((ab, sb, xb, zb))) if aa == ab && sa != sb => {
            // Both grids at the coarser scale.
            let (shift_a, shift_b) = if sa < sb { (sb - sa, 0) } else { (0, sa - sb) };
            ((xa >> shift_a) - (xb >> shift_b)).abs() <= 1 && ((za >> shift_a) - (zb >> shift_b)).abs() <= 1
        }
        _ => false,
    }
}

/// How two blocks relate, for the log lines: "same", "neighbour" or the other block in hex.
pub fn block_text(this: u32, anchor: u32) -> String {
    if this == anchor {
        "same".to_string()
    } else if same_chunk(this, anchor) {
        "neighbour".to_string()
    } else {
        format!("{this:#x}")
    }
}

/// `to`'s position in `from`'s frame: the same block as it is; an open-world tile of the same area and scale shifted by
/// the grid offset between the two tiles. None: not comparable (different maps or scales).
pub fn in_one_frame(from: (u32, [f32; 3]), to: (u32, [f32; 3])) -> Option<[f32; 3]> {
    if from.0 == to.0 {
        return Some(to.1);
    }
    let (af, sf, xf, zf) = tile(from.0)?;
    let (at, st, xt, zt) = tile(to.0)?;
    if af != at || sf != st {
        return None;
    }
    let size = TILE_M * (1u32 << sf) as f32;
    Some([to.1[0] + (xt - xf) as f32 * size, to.1[1], to.1[2] + (zt - zf) as f32 * size])
}

/// Why a player is near or far.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NearWhy {
    /// The same chunk, within [`NEAR_M`].
    Close,
    /// The same chunk, further than [`NEAR_M`].
    TooFar,
    /// The same chunk, a position not read: near.
    PositionUnread,
    /// Not the anchor's chunk: far.
    OtherChunk,
}

impl NearWhy {
    pub fn text(self) -> &'static str {
        match self {
            NearWhy::Close => "within the near distance",
            NearWhy::TooFar => "beyond the near distance",
            NearWhy::PositionUnread => "position unread - same chunk counts as near",
            NearWhy::OtherChunk => "another chunk",
        }
    }
}

/// One answer of the nearby rule.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Near {
    pub near: bool,
    /// The distance when both positions were read and comparable.
    pub dist_m: Option<f32>,
    pub why: NearWhy,
}

/// Whether `this` (its block and position, if read) is near `anchor` (decision 2).
pub fn near(this: (u32, Option<[f32; 3]>), anchor: (u32, Option<[f32; 3]>)) -> Near {
    if !same_chunk(this.0, anchor.0) {
        return Near { near: false, dist_m: None, why: NearWhy::OtherChunk };
    }
    let (Some(p), Some(a)) = (this.1, anchor.1) else {
        return Near { near: true, dist_m: None, why: NearWhy::PositionUnread };
    };
    let Some(q) = in_one_frame((anchor.0, a), (this.0, p)) else {
        return Near { near: true, dist_m: None, why: NearWhy::PositionUnread };
    };
    let d = ((q[0] - a[0]).powi(2) + (q[1] - a[1]).powi(2) + (q[2] - a[2]).powi(2)).sqrt();
    // Spec 09's copy of this rule (merged into this one): a distance that is not a number reads as unread, so near.
    if !d.is_finite() {
        return Near { near: true, dist_m: None, why: NearWhy::PositionUnread };
    }
    if d <= NEAR_M {
        Near { near: true, dist_m: Some(d), why: NearWhy::Close }
    } else {
        Near { near: false, dist_m: Some(d), why: NearWhy::TooFar }
    }
}

/// The distance between two positions already in one frame (both games' physics positions, research 6).
pub fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEGACY: u32 = 0x0A00_0000;
    // m60_42_36_00 and its neighbours.
    const TILE: u32 = 0x3C2A_2400;
    const EAST: u32 = 0x3C2B_2400;
    const TWO_EAST: u32 = 0x3C2C_2400;

    #[test]
    fn same_block_and_50_m_is_near() {
        let at = near((LEGACY, Some([50.0, 0.0, 0.0])), (LEGACY, Some([0.0; 3])));
        assert!(at.near);
        assert_eq!(at.why, NearWhy::Close);
        assert!((at.dist_m.unwrap() - 50.0).abs() < 0.01);
        let beyond = near((LEGACY, Some([50.5, 0.0, 0.0])), (LEGACY, Some([0.0; 3])));
        assert!(!beyond.near);
        assert_eq!(beyond.why, NearWhy::TooFar);
        // Height counts (3D).
        assert!(!near((LEGACY, Some([30.0, 45.0, 0.0])), (LEGACY, Some([0.0; 3]))).near);
    }

    #[test]
    fn a_neighbouring_tile_counts() {
        assert!(same_chunk(TILE, EAST));
        assert!(same_chunk(TILE, 0x3C29_2300));
        assert_eq!(block_text(EAST, TILE), "neighbour");
        assert_eq!(block_text(TILE, TILE), "same");
        // 5 m apart across the tile edge.
        let n = near((EAST, Some([3.0, 10.0, 100.0])), (TILE, Some([254.0, 10.0, 100.0])));
        assert!(n.near);
        assert!((n.dist_m.unwrap() - 5.0).abs() < 0.01);
        // Another scale or another area is not one chunk.
        assert!(!same_chunk(TILE, 0x3C2A_2401));
        assert!(!same_chunk(TILE, 0x3D2A_2400));
    }

    #[test]
    fn two_tiles_apart_is_far() {
        assert!(!same_chunk(TILE, TWO_EAST));
        let n = near((TWO_EAST, Some([0.0; 3])), (TILE, Some([255.0, 0.0, 0.0])));
        assert!(!n.near);
        assert_eq!(n.why, NearWhy::OtherChunk);
        // A legacy dungeon and the open world, two dungeon blocks: far.
        assert!(!near((LEGACY, None), (TILE, None)).near);
        assert!(!near((0x0A01_0000, Some([0.0; 3])), (LEGACY, Some([0.0; 3]))).near);
        assert_eq!(block_text(0x0A01_0000, LEGACY), "0xa010000");
    }

    #[test]
    fn an_unreadable_position_in_the_chunk_is_near() {
        let n = near((LEGACY, None), (LEGACY, Some([0.0; 3])));
        assert!(n.near);
        assert_eq!(n.why, NearWhy::PositionUnread);
        assert_eq!(n.dist_m, None);
        assert!(near((EAST, Some([0.0; 3])), (TILE, None)).near);
    }

    #[test]
    fn positions_shift_by_the_tile_offset() {
        assert_eq!(in_one_frame((TILE, [0.0; 3]), (EAST, [1.0, 2.0, 3.0])), Some([257.0, 2.0, 3.0]));
        assert_eq!(in_one_frame((EAST, [0.0; 3]), (TILE, [1.0, 2.0, 3.0])), Some([-255.0, 2.0, 3.0]));
        // A scale-1 tile is twice as large.
        assert_eq!(in_one_frame((0x3C15_1201, [0.0; 3]), (0x3C15_1301, [0.0, 0.0, 1.0])), Some([0.0, 0.0, 513.0]));
        assert_eq!(in_one_frame((LEGACY, [0.0; 3]), (LEGACY, [4.0, 5.0, 6.0])), Some([4.0, 5.0, 6.0]));
        assert_eq!(in_one_frame((LEGACY, [0.0; 3]), (TILE, [0.0; 3])), None);
        assert!((distance([0.0; 3], [3.0, 4.0, 0.0]) - 5.0).abs() < 1e-6);
    }

    /// docs/plans/2026-12-09b/03: a copy's large-tile id is the same place as the small tile it holds (live: a remote
    /// rider read 0x3C0A0902 for 0x3C2A2500); another large tile, another area or a dungeon block is not.
    #[test]
    fn a_large_tile_holds_its_small_tiles() {
        assert!(same_place(0x3C0A_0902, 0x3C2A_2500));
        assert!(same_place(0x3C2A_2500, 0x3C0A_0902), "either order");
        assert!(same_place(0x3C15_1201, 0x3C2A_2500), "the scale-1 tile holding it");
        assert!(same_place(TILE, TILE) && same_place(TILE, EAST), "one chunk is one place");
        assert!(!same_place(0x3C0C_0902, 0x3C2A_2500), "two large tiles away");
        assert!(!same_place(0x3D0A_0902, 0x3C2A_2500), "another area");
        assert!(!same_place(LEGACY, 0x3C0A_0902));
        assert!(same_place(LEGACY, LEGACY));
        assert!(!same_place(0x0A01_0000, LEGACY), "another dungeon block");
    }

    /// Spec 09's copy of the rule (merged here): a position that is not a number in the same chunk reads as unread.
    #[test]
    fn a_distance_that_is_not_a_number_is_unread() {
        let n = near((LEGACY, Some([f32::NAN, 0.0, 0.0])), (LEGACY, Some([0.0; 3])));
        assert!(n.near);
        assert_eq!(n.why, NearWhy::PositionUnread);
        assert_eq!(n.dist_m, None);
    }
}
