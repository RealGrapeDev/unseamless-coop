//! The images samples land in. An image is looked up the first time an address points into it, with no loader call and
//! never while a thread is suspended. Its function table is copied once, so a DLL that is unloaded later cannot take
//! the table away under the walk.

use crate::os;

/// The index samples use for an address in no known image (a hook's trampoline, code made at run time).
pub const NO_MODULE: u8 = 255;
const MAX: usize = 240;

pub struct Module {
    pub base: u64,
    pub end: u64,
    pub index: u8,
    pub name: String,
    pub stamp: u32,
    pub table: Vec<[u32; 3]>,
}

pub struct Modules {
    /// Those mapped now, sorted by base.
    live: Vec<Module>,
    next: usize,
    /// 64 KiB pieces recently found to hold no image.
    none: [u64; 64],
}

struct Headers {
    size: u32,
    stamp: u32,
    pdata: (u32, u32),
}

fn headers(base: u64) -> Option<Headers> {
    let pe = base + u64::from(os::read_u32(base + 0x3c)?);
    if os::read_u32(pe)? != 0x4550 || os::read_u32(pe + 24)? & 0xffff != 0x20b {
        return None;
    }
    let directories = os::read_u32(pe + 24 + 108)?;
    let pdata = if directories > 3 { (os::read_u32(pe + 24 + 112 + 24)?, os::read_u32(pe + 24 + 112 + 28)?) } else { (0, 0) };
    Some(Headers { size: os::read_u32(pe + 24 + 56)?, stamp: os::read_u32(pe + 8)?, pdata })
}

/// The image's function table, copied; empty entries are dropped.
pub fn function_table(base: u64) -> Option<Vec<[u32; 3]>> {
    let h = headers(base)?;
    if h.pdata.0 == 0 || h.pdata.1 > 64 << 20 {
        return Some(vec![]);
    }
    let mut raw = vec![0u8; h.pdata.1 as usize / 12 * 12];
    if !os::read(base + u64::from(h.pdata.0), &mut raw) {
        return None;
    }
    let word = |b: &[u8], i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    let mut t: Vec<[u32; 3]> = raw.as_chunks::<12>().0.iter().map(|b| [word(b, 0), word(b, 4), word(b, 8)]).filter(|f| f[0] != 0).collect();
    if !t.is_sorted_by_key(|f| f[0]) {
        t.sort_unstable();
    }
    Some(t)
}

/// What identifies an exe or DLL build: a hash over its headers as they are on disk. The loader rewrites one field, the
/// image base, which is left out. The offline tool computes the same from the file.
pub fn identity(base: u64) -> Option<u64> {
    let pe = os::read_u32(base + 0x3c)? as usize;
    let mut b = [0u8; 0x400];
    if pe + 24 + 32 > b.len() || !os::read(base, &mut b) {
        return None;
    }
    b[pe + 24 + 24..pe + 24 + 32].fill(0);
    Some(b.iter().fold(0xcbf2_9ce4_8422_2325, |h, &x| (h ^ u64::from(x)).wrapping_mul(0x100_0000_01b3)))
}

impl Default for Modules {
    fn default() -> Self {
        Modules { live: Vec::with_capacity(MAX), next: 0, none: [0; 64] }
    }
}

impl Modules {
    pub fn find(&self, at: u64) -> Option<&Module> {
        let i = self.live.partition_point(|m| m.base <= at);
        self.live.get(i.checked_sub(1)?).filter(|m| at < m.end)
    }

    /// Looks an unknown address up. Returns the image when it is new, so the caller can write it to the file.
    pub fn discover(&mut self, at: u64) -> Option<&Module> {
        let piece = at >> 16;
        let seat = piece as usize % self.none.len();
        if self.none[seat] == piece || self.find(at).is_some() {
            return None;
        }
        let found = os::image_at(at).filter(|_| self.next < MAX).and_then(|(base, name)| {
            let h = headers(base)?;
            (at < base + u64::from(h.size)).then_some((base, name, h))
        });
        let Some((base, name, h)) = found else {
            self.none[seat] = piece;
            return None;
        };
        let end = base + u64::from(h.size);
        self.live.retain(|m| m.end <= base || m.base >= end);
        let i = self.live.partition_point(|m| m.base < base);
        let table = function_table(base).unwrap_or_default();
        self.live.insert(i, Module { base, end, index: self.next as u8, name: os::clean_name(&name), stamp: h.stamp, table });
        self.next += 1;
        self.live.get(i)
    }

    /// Forgets images that were unloaded or replaced. True when any was.
    pub fn refresh(&mut self) -> bool {
        self.none.fill(0);
        let n = self.live.len();
        self.live.retain(|m| os::image_at(m.base).is_some_and(|(b, _)| b == m.base) && headers(m.base).is_some_and(|h| h.stamp == m.stamp));
        self.live.len() != n
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn our_own_image_is_found_once_and_a_stack_address_is_not() {
        let mut m = Modules::default();
        let here = identity as *const () as u64;
        let first = m.discover(here).expect("the test exe");
        assert!(first.table.len() > 100 && first.index == 0);
        assert!(m.discover(here).is_none() && m.find(here).is_some());
        let local = 0u8;
        assert!(m.discover(&raw const local as u64).is_none() && m.find(&raw const local as u64).is_none());
        assert!(!m.refresh());
    }
}
