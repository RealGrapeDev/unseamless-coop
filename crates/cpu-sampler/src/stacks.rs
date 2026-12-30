//! Call chains, stored once each. A chain is a path in a tree whose root side is the thread's start; a sample then
//! only names the tree node of its innermost caller.

use crate::modules::{Modules, NO_MODULE};
use crate::unwind::{self, From, Functions, Memory, Step, Window};

/// Deeper chains are cut at the outer end.
pub const DEPTH: usize = 64;
const CACHE: usize = 1 << 14;

/// How a chain ended.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum End {
    /// At the thread's start.
    Whole,
    /// The copied window or the depth limit ended first.
    Cut,
    /// A frame that cannot be unwound: code without a table entry (hook trampolines, protected code).
    Lost,
}

struct Live;
impl Memory for Live {
    fn read(&self, at: u64, out: &mut [u8]) -> bool {
        crate::os::read(at, out)
    }
}

#[derive(Clone, Copy)]
struct Seen {
    /// The address, with the top bit set for a top frame.
    at: u64,
    /// Module index << 32 | offset.
    place: u64,
    step: Step,
}

pub struct Stacks {
    cache: Box<[Seen]>,
    /// (parent node, place). Node 0 is the root.
    nodes: Vec<(u32, u64)>,
    limit: usize,
    seats: Box<[u32]>,
    chain: [u64; DEPTH],
    /// Nodes already written to the file.
    pub written: usize,
    /// Addresses whose image is not known yet.
    pub unknown: Vec<u64>,
}

fn mix(v: u64) -> usize {
    let h = (v ^ v >> 29).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    (h ^ h >> 32) as usize
}

impl Stacks {
    /// `bits`: room for 2^bits nodes (at most 24, the width in the file).
    pub fn new(bits: u32) -> Self {
        let mut nodes = Vec::with_capacity(1 << bits);
        nodes.push((0, 0));
        Stacks {
            cache: vec![Seen { at: 0, place: 0, step: Step::Unknown }; CACHE].into(),
            nodes,
            limit: 1 << bits,
            seats: vec![0; 2 << bits].into(),
            chain: [0; DEPTH],
            written: 1,
            unknown: Vec::with_capacity(16),
        }
    }

    pub fn forget_code(&mut self) {
        self.cache.fill(Seen { at: 0, place: 0, step: Step::Unknown });
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn new_nodes(&self) -> &[(u32, u64)] {
        &self.nodes[self.written..]
    }

    fn see(&mut self, modules: &Modules, pc: u64, top: bool) -> (u64, Step) {
        let at = pc | u64::from(top) << 63;
        let seat = mix(at) & (CACHE - 1);
        let s = self.cache[seat];
        if s.at == at {
            return (s.place, s.step);
        }
        let Some(m) = modules.find(pc) else {
            if self.unknown.len() < self.unknown.capacity() {
                self.unknown.push(pc);
            }
            // Code outside any image has no table. At the top it may be a leaf (a hook's trampoline), which is a guess.
            let step = if top { Step::Frame { ret: (From::Rsp, 0), rbp: None } } else { Step::Unknown };
            return (u64::from(NO_MODULE) << 32 | pc & 0xffff_ffff, step);
        };
        let place = u64::from(m.index) << 32 | (pc - m.base);
        let step = unwind::step(&Live, &Functions { base: m.base, table: &m.table }, pc, top);
        self.cache[seat] = Seen { at, place, step };
        (place, step)
    }

    fn node(&mut self, parent: u32, place: u64) -> Option<u32> {
        let mask = self.seats.len() - 1;
        let mut seat = mix(place.wrapping_mul(31) ^ u64::from(parent) << 40) & mask;
        loop {
            match self.seats[seat] {
                0 => break,
                n if self.nodes[n as usize] == (parent, place) => return Some(n),
                _ => seat = (seat + 1) & mask,
            }
        }
        if self.nodes.len() >= self.limit {
            return None;
        }
        let n = self.nodes.len() as u32;
        self.nodes.push((parent, place));
        self.seats[seat] = n;
        Some(n)
    }

    /// The top address as module and offset, the node of its caller (0 = none) and how the chain ended.
    /// `last` is the thread's previous chain, outermost first: most of it repeats, which saves the lookups.
    pub fn walk(
        &mut self,
        modules: &Modules,
        window: Option<Window>,
        [pc, mut rsp, mut rbp]: [u64; 3],
        last: &mut Vec<(u64, u32)>,
    ) -> (u64, u32, End) {
        let (top, mut step) = self.see(modules, pc, true);
        let Some(window) = window else { return (top, 0, End::Cut) };
        let mut n = 0;
        let end = loop {
            if step == Step::Unknown {
                break End::Lost;
            }
            let Some(caller) = unwind::apply(step, &window, &mut rsp, &mut rbp) else { break End::Cut };
            if caller == 0 {
                break End::Whole;
            }
            let (place, next) = self.see(modules, caller, false);
            if place >> 32 == u64::from(NO_MODULE) {
                // Either a trampoline or a wrong turn. Neither is worth a tree node, and there is no way on.
                break End::Lost;
            }
            self.chain[n] = place;
            n += 1;
            if n == DEPTH {
                break End::Cut;
            }
            step = next;
        };
        let mut parent = 0;
        let mut same = true;
        for k in 0..n {
            let place = self.chain[n - 1 - k];
            if same && last.get(k).is_some_and(|l| l.0 == place) {
                parent = last[k].1;
                continue;
            }
            if same {
                last.truncate(k);
                same = false;
            }
            match self.node(parent, place) {
                Some(id) => parent = id,
                // The tree is full: the sample keeps the part that is known.
                None => return (top, parent, End::Cut),
            }
            last.push((place, parent));
        }
        (top, parent, end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_chain_is_stored_once_and_a_full_tree_stops_growing() {
        let mut s = Stacks::new(3);
        let a = s.node(0, 10).unwrap();
        let b = s.node(a, 11).unwrap();
        assert_eq!((s.node(0, 10), s.node(a, 11)), (Some(a), Some(b)));
        assert_ne!(s.node(b, 10), Some(a));
        while s.len() < 8 {
            let n = s.len() as u64;
            s.node(0, 100 + n).unwrap();
        }
        assert_eq!(s.node(0, 999), None);
        assert_eq!(s.node(a, 11), Some(b));
    }
}
