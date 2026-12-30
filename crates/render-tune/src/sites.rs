//! The byte check of game code (pure): is a watched function still the one on disk, and if not, where does the change
//! lead? Another tool in the process may have hooked it first (ERSS changes the game's code too). Nothing here writes.
//! [`Call`] describes the one kind of place this crate changes itself: a 5-byte call whose target is replaced.

/// A range of game code that a part of this crate relies on or that the plan wants to know about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Site {
    pub name: &'static str,
    /// Offset from the image base (the listed address minus 0x140000000), and the length in bytes.
    pub rva: u32,
    pub len: u32,
}

/// A 5-byte relative call in the game's code, by listed addresses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Call {
    pub name: &'static str,
    pub at: u64,
    pub target: u64,
}

impl Call {
    /// The five bytes of 2.7.2.0. A relative call is the same wherever the image is loaded.
    pub const fn bytes(&self) -> [u8; 5] {
        let rel = (self.target.wrapping_sub(self.at + 5) as u32).to_le_bytes();
        [0xE8, rel[0], rel[1], rel[2], rel[3]]
    }
}

pub const fn call(name: &'static str, at: u64, target: u64) -> Call {
    Call { name, at, target }
}

/// The four bytes of a relative call at `at` that leads to `to`; `None` when that is too far away.
pub fn relative(at: u64, to: u64) -> Option<[u8; 4]> {
    i32::try_from(to.wrapping_sub(at + 5) as i64).ok().map(i32::to_le_bytes)
}

/// The four target bytes of a call at `at` lie in one cache line, so another processor sees them change at once.
pub const fn in_one_line(at: u64) -> bool {
    (at + 1) / 64 == (at + 4) / 64
}

const fn site(name: &'static str, va: u64, len: u32) -> Site {
    Site { name, rva: (va - 0x1_4000_0000) as u32, len }
}

/// The 5-byte call that updates one moving object's ray-tracing shape (the only caller of 0x141AA14D0).
pub const UPDATE_CALL: Site = site("ray-tracing update call", 0x1_41AC_334D, 5);
/// The two calls the overlapped updates replace: the update itself, and the loop over the moving objects that every
/// ray-tracing job runs once on its own command list.
pub const UPDATE: Call = call("ray-tracing update", 0x1_41AC_334D, 0x1_41AA_14D0);
pub const LOOP: Call = call("ray-tracing object loop", 0x1_41AB_1175, 0x1_41AA_EE90);
/// The two readers of the light-box byte.
pub const BOX_LIST: Site = site("light box list", 0x1_41A8_E180, 0xB10);
pub const BOX_DRAW: Site = site("light box drawing", 0x1_41A8_F890, 0x7E0);
/// The stored far shadows: the refresh rule and the dynamic pass over it.
pub const SHADOW_RULE: Site = site("far shadow refresh", 0x1_41AE_89D0, 0xA33);
pub const SHADOW_VALUES: Site = site("far shadow values", 0x1_40CC_DE20, 0x283);

/// The video memory pools' growth and the pipeline store's clean-up.
pub const BLOCK_NEW: Site = site("video memory block creation", 0x1_41B0_54F0, 0xED);
pub const BLOCK_USE: Site = site("video memory pools", 0x1_41B0_5780, 0x136);
pub const PIPELINE_DROP: Site = site("pipeline clean-up", 0x1_41B0_2890, 0x327);

/// Everything the overlapped updates rely on: what they replace, what they call instead, and what surrounds them.
pub const OVERLAP: [Site; 13] = [
    UPDATE_CALL,
    site("ray-tracing object pass", 0x1_41AC_3030, 0x3E2),
    site("ray-tracing skinning", 0x1_41AC_3420, 0xF51),
    site("ray-tracing update", 0x1_41AA_14D0, 0xCA),
    site("ray-tracing shape update", 0x1_41BF_0390, 0x9C),
    site("ray-tracing job", 0x1_41AB_1130, 0xA3),
    site("ray-tracing object loop", 0x1_41AA_EE90, 0x86),
    site("ray-tracing scratch memory", 0x1_41A3_D9C0, 0x175),
    site("barrier entry", 0x1_41E9_0200, 0x14),
    site("barrier", 0x1_41E9_1680, 0x261),
    site("shape build entry", 0x1_41E9_0CA0, 0x0C),
    site("shape build", 0x1_41E9_11E0, 0x110),
    site("buffer creation", 0x1_419F_22A0, 0x169),
];

/// Everything that is compared. How it was found: function table (.pdata) begin and length of the addresses in the
/// research notes of 2026-12-28, with scripts/port/peek.cjs.
pub const WATCHED: [Site; 28] = [
    OVERLAP[0],
    OVERLAP[1],
    OVERLAP[2],
    OVERLAP[3],
    OVERLAP[4],
    OVERLAP[5],
    OVERLAP[6],
    OVERLAP[7],
    OVERLAP[8],
    OVERLAP[9],
    OVERLAP[10],
    OVERLAP[11],
    OVERLAP[12],
    site("frame limiter", 0x1_40E8_5F20, 0x9CC),
    site("frame function", 0x1_40DE_D8D0, 0x44F),
    site("graphics frame begin", 0x1_419E_8EE0, 0x87A),
    site("graphics frame end", 0x1_419E_99B0, 0x32E),
    site("graphics card wait", 0x1_419E_FE60, 0xDE),
    site("present", 0x1_40B1_A6C0, 0x3B4),
    BOX_LIST,
    BOX_DRAW,
    SHADOW_RULE,
    SHADOW_VALUES,
    site("texture creation", 0x1_41E9_3FD0, 0xB58),
    site("pipeline creation", 0x1_41B0_31D0, 0x3DF),
    BLOCK_NEW,
    BLOCK_USE,
    PIPELINE_DROP,
];

/// Runs of changed bytes: (offset, length). Changes closer than 8 bytes are one run (one patch rarely changes every
/// byte it writes over).
pub fn runs(disk: &[u8], live: &[u8]) -> Vec<(u32, u32)> {
    let mut out: Vec<(u32, u32)> = Vec::new();
    for (i, _) in disk.iter().zip(live).enumerate().filter(|(_, (a, b))| a != b) {
        let i = i as u32;
        match out.last_mut() {
            Some((at, len)) if i < *at + *len + 8 => *len = i - *at + 1,
            _ => out.push((i, 1)),
        }
    }
    out
}

/// Where a jump or call at `at` leads, decoded from `code` (its bytes, 16 or fewer).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Leads {
    To(u64),
    /// `jmp/call [rip+x]`: the target is the 8 bytes at this address.
    Through(u64),
    Nowhere,
}

pub fn leads(at: u64, code: &[u8]) -> Leads {
    let rel = |o: usize| code.get(o..o + 4).map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as i64);
    let abs = |o: usize| code.get(o..o + 8).map(|b| u64::from_le_bytes(b.try_into().unwrap_or_default()));
    let to = |next: u64, r: Option<i64>| r.map_or(Leads::Nowhere, |r| Leads::To(next.wrapping_add_signed(r)));
    match code {
        [0xE8 | 0xE9, ..] => to(at + 5, rel(1)),
        [0xEB, d, ..] => Leads::To((at + 2).wrapping_add_signed(*d as i8 as i64)),
        [0xFF, 0x25 | 0x15, ..] => match rel(2) {
            Some(r) => Leads::Through((at + 6).wrapping_add_signed(r)),
            None => Leads::Nowhere,
        },
        // mov rax|r10|r11, imm64 (then a jump through it).
        [0x48, 0xB8, ..] | [0x49, 0xBA | 0xBB, ..] => abs(2).map_or(Leads::Nowhere, Leads::To),
        _ => Leads::Nowhere,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_update_call_leads_to_the_update_function() {
        let at = 0x1_4000_0000 + UPDATE_CALL.rva as u64;
        assert_eq!(UPDATE.at, at);
        assert_eq!(UPDATE.bytes(), [0xE8, 0x7E, 0xE1, 0xFD, 0xFF]);
        assert_eq!(leads(at, &UPDATE.bytes()), Leads::To(0x1_41AA_14D0));
        assert!(OVERLAP.iter().all(|s| WATCHED.contains(s)));
    }

    #[test]
    fn jumps_are_decoded() {
        assert_eq!(leads(0x1000, &[0xE9, 0xFB, 0xFF, 0xFF, 0xFF]), Leads::To(0x1000));
        assert_eq!(leads(0x1000, &[0xEB, 0xFE]), Leads::To(0x1000));
        assert_eq!(leads(0x1000, &[0xFF, 0x25, 0, 0, 0, 0]), Leads::Through(0x1006));
        assert_eq!(leads(0, &[0x48, 0xB8, 1, 0, 0, 0, 0, 0, 0, 0, 0xFF, 0xE0]), Leads::To(1));
        assert_eq!(leads(0, &[0xE9, 0, 0]), Leads::Nowhere);
        assert_eq!(leads(0, &[0x90; 16]), Leads::Nowhere);
        assert_eq!(leads(0, &[]), Leads::Nowhere);
    }

    #[test]
    fn a_replaced_call_leads_where_it_should() {
        let rel = relative(UPDATE.at, 0x1_4600_0000).unwrap();
        assert_eq!(leads(UPDATE.at, &[0xE8, rel[0], rel[1], rel[2], rel[3]]), Leads::To(0x1_4600_0000));
        assert_eq!(relative(0x1_4000_0000, 0x1_4000_0000 + (1 << 31) + 5), None);
        assert_eq!(relative(0x1_4000_0000, 0x7FF8_0000_0000), None);
        assert!(in_one_line(0x3B) && in_one_line(0x3F) && !in_one_line(0x3C) && !in_one_line(0x3E));
    }

    #[test]
    fn close_changes_are_one_run() {
        let disk = [0u8; 64];
        let mut live = disk;
        assert!(runs(&disk, &live).is_empty());
        for i in [3, 4, 9, 40] {
            live[i] = 1;
        }
        assert_eq!(runs(&disk, &live), vec![(3, 7), (40, 1)]);
    }
}
