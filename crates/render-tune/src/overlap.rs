//! R3, the overlapped ray-tracing updates (pure): which scratch memory an update gets and when a barrier is due.
//!
//! With ray tracing on, every moving object skins its vertices and then updates its ray-tracing shape. The game gives
//! every update the same scratch memory, so each one has to wait for the one before (0x141AA14D0 puts a barrier on
//! scratch and shape behind every update). In a recorded Limgrave frame that is 218 updates one after another. Here
//! each update gets scratch memory of its own and the barriers go, except one behind the last update of each command
//! list and one whenever a list has used all its slots.
//!
//! Why nothing still reads what another writes:
//! - scratch: a slot belongs to one command list and is used once between two of that list's barriers; the lists run one
//!   after another on one queue, and each ends with a barrier;
//! - shapes: an update reads and writes only its own shape in place. The same shape a second time in a list gets a
//!   barrier first. Whoever reads the shapes (the scene build, the rays) comes in a later list, behind the barrier;
//! - vertices: skinning writes them in the write state and hands them over with a transition to the read state before
//!   the update, and the next write starts with a transition out of the read state. A transition waits for the reads
//!   and writes of the states it leaves, so those orders do not need the removed barriers. The game keeps doing both.
//!
//! The same rule run over five recorded frames (580 updates) finds no overlap (re-output, build-r2r4/hazards.py), and
//! replays of all five give the game's picture (build-fix/replay): bit for bit in four, and in the ocean one but for five
//! pixels that also change between two replays without the rule.

/// Updates of one list that may run at the same time. The fullest list in the recorded frames had 21.
pub const SLOTS: usize = 32;
/// Lists at a time; the game records 12.
pub const LISTS: usize = 16;
/// One slot's size, the smallest a buffer of its own can be. The largest update seen needs 1152 bytes.
pub const SLOT_BYTES: u32 = 0x1_0000;

/// What to do with one update.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plan {
    /// Wait for the updates of this list that are still running first.
    pub barrier: bool,
    pub how: How,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    /// The game's own function, with its scratch memory and its barrier.
    Game(Why),
    /// Our scratch memory in this slot, no barrier behind it.
    Slot(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// A shape built for the first time needs far more scratch memory.
    FirstBuild,
    TooLarge,
    /// The slot's buffer does not exist yet; it is made at the next frame start.
    NoBuffer,
}

/// One command list between its first update and its closing barrier.
#[derive(Clone, Copy, Debug)]
pub struct List {
    /// The shapes updated since the last barrier; their number is the next free slot.
    shapes: [usize; SLOTS],
    open: usize,
}

impl List {
    pub const EMPTY: Self = Self { shapes: [0; SLOTS], open: 0 };
}

impl Default for List {
    fn default() -> Self {
        Self::EMPTY
    }
}

impl List {
    pub fn plan(&self, shape: usize, first_build: bool, scratch: u64, has_buffer: impl FnOnce(usize) -> bool) -> Plan {
        let running = self.shapes.iter().take(self.open).any(|s| *s == shape);
        let slot = if running { 0 } else { self.open };
        let how = if first_build {
            How::Game(Why::FirstBuild)
        } else if scratch == 0 || scratch > SLOT_BYTES as u64 {
            How::Game(Why::TooLarge)
        } else if slot >= SLOTS || !has_buffer(slot) {
            How::Game(Why::NoBuffer)
        } else {
            How::Slot(slot)
        };
        Plan { barrier: running, how }
    }

    /// A full barrier was recorded.
    pub fn waited(&mut self) {
        self.open = 0;
    }

    /// The update was recorded into its slot. `true`: that was the last one, a barrier has to follow now.
    pub fn recorded(&mut self, shape: usize) -> bool {
        if let Some(s) = self.shapes.get_mut(self.open) {
            *s = shape;
            self.open += 1;
        }
        self.open >= SLOTS
    }

    /// Updates that nothing has waited for yet.
    pub fn open(&self) -> usize {
        self.open
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the graphics card sees of one list.
    #[derive(Debug, PartialEq)]
    enum Op {
        Barrier,
        /// Shape, scratch slot (`None`: the game's shared scratch, with the game's own barrier behind it).
        Update(usize, Option<usize>),
    }

    fn run(list: &mut List, updates: &[(usize, bool, u64)], buffers: usize) -> Vec<Op> {
        let mut ops = Vec::new();
        for (shape, first, scratch) in updates {
            let plan = list.plan(*shape, *first, *scratch, |s| s < buffers);
            if plan.barrier {
                ops.push(Op::Barrier);
                list.waited();
            }
            match plan.how {
                How::Game(_) => ops.push(Op::Update(*shape, None)),
                How::Slot(s) => {
                    ops.push(Op::Update(*shape, Some(s)));
                    if list.recorded(*shape) {
                        ops.push(Op::Barrier);
                        list.waited();
                    }
                }
            }
        }
        if list.open() > 0 {
            ops.push(Op::Barrier);
            list.waited();
        }
        ops
    }

    /// Two updates between which no barrier lies must share neither shape nor scratch.
    fn check(ops: &[Op]) {
        let mut running: Vec<(usize, usize)> = Vec::new();
        for op in ops {
            match op {
                Op::Barrier => running.clear(),
                Op::Update(shape, slot) => {
                    assert!(running.iter().all(|(s, _)| s != shape), "shape {shape} twice at once");
                    if let Some(slot) = slot {
                        assert!(*slot < SLOTS && running.iter().all(|(_, s)| s != slot), "slot {slot} twice at once");
                        running.push((*shape, *slot));
                    }
                }
            }
        }
        assert!(running.is_empty(), "the list ends with nothing running");
    }

    #[test]
    fn a_usual_list_has_one_barrier() {
        let updates: Vec<_> = (1..=21).map(|i| (i, false, 1152)).collect();
        let ops = run(&mut List::default(), &updates, SLOTS);
        check(&ops);
        assert_eq!(ops.iter().filter(|o| **o == Op::Barrier).count(), 1);
        assert_eq!(ops.last(), Some(&Op::Barrier));
    }

    #[test]
    fn a_long_list_waits_when_its_slots_are_used_up() {
        let updates: Vec<_> = (1..=70).map(|i| (i, false, 256)).collect();
        let ops = run(&mut List::default(), &updates, SLOTS);
        check(&ops);
        assert_eq!(ops.iter().filter(|o| **o == Op::Barrier).count(), 3);
    }

    #[test]
    fn what_does_not_fit_goes_the_games_way() {
        let l = List::default();
        let all = |_: usize| true;
        assert_eq!(l.plan(1, true, 512, all).how, How::Game(Why::FirstBuild));
        assert_eq!(l.plan(1, false, SLOT_BYTES as u64 + 1, all).how, How::Game(Why::TooLarge));
        assert_eq!(l.plan(1, false, 0, all).how, How::Game(Why::TooLarge));
        assert_eq!(l.plan(1, false, 512, |_| false).how, How::Game(Why::NoBuffer));
        assert_eq!(l.plan(1, false, SLOT_BYTES as u64, all).how, How::Slot(0));
    }

    #[test]
    fn a_shape_that_is_still_running_is_waited_for_even_on_the_games_way() {
        let mut l = List::default();
        l.recorded(7);
        assert_eq!(l.plan(7, true, 512, |_| true), Plan { barrier: true, how: How::Game(Why::FirstBuild) });
        assert_eq!(l.plan(7, false, 512, |_| true), Plan { barrier: true, how: How::Slot(0) });
        assert!(!l.plan(8, true, 512, |_| true).barrier);
    }

    #[test]
    fn no_order_of_updates_overlaps() {
        let mut seed = 0x9E37_79B9u32;
        let mut next = |n: u32| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed % n
        };
        for _ in 0..2_000 {
            let n = next(120);
            let shapes = 1 + next(60);
            let updates: Vec<_> =
                (0..n).map(|_| (1 + next(shapes) as usize, next(9) == 0, if next(12) == 0 { 0x2_0000 } else { 1024 })).collect();
            let buffers = next(SLOTS as u32 + 1) as usize;
            let mut list = List::default();
            check(&run(&mut list, &updates, buffers));
            // The same list object serves the next frame.
            check(&run(&mut list, &updates, SLOTS));
        }
    }
}
