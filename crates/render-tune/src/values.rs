//! The fixes that only change numbers (pure): R2's smaller video memory blocks and longer kept pipelines, R4's light
//! ray-tracing profile. Each knows the game's numbers exactly; anything else in their place ends the part.

/// What the fix does with the numbers it just read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step<const N: usize> {
    Keep,
    /// Numbers the game itself uses for another setting: nothing to do now, but not a fault.
    Elsewhere,
    Write([u32; N]),
    /// Off from now on; `restore` is written first when the fields still hold ours.
    Off { why: &'static str, restore: Option<[u32; N]> },
}

/// How often the game's numbers may come back before we take it that somebody else owns the fields.
const REWRITES_MAX: u32 = 50;

#[derive(Clone, Debug)]
pub struct Numbers<const N: usize> {
    vanilla: [u32; N],
    ours: [u32; N],
    /// Other sets the game may put there (another quality level).
    known: &'static [[u32; N]],
    written: bool,
    rewrites: u32,
}

impl<const N: usize> Numbers<N> {
    pub fn new(vanilla: [u32; N], ours: [u32; N], known: &'static [[u32; N]]) -> Self {
        Self { vanilla, ours, known, written: false, rewrites: 0 }
    }

    pub fn step(&mut self, seen: [u32; N]) -> Step<N> {
        if self.written && seen == self.ours {
            return Step::Keep;
        }
        if seen == self.vanilla {
            if self.written {
                self.rewrites += 1;
            }
            if self.rewrites > REWRITES_MAX {
                return Step::Off { why: "the game's numbers keep coming back: something else writes them", restore: None };
            }
            self.written = true;
            return Step::Write(self.ours);
        }
        if self.known.contains(&seen) {
            return Step::Elsewhere;
        }
        Step::Off { why: "neither the game's numbers nor ours", restore: None }
    }

    pub fn undo(&mut self, seen: [u32; N]) -> Step<N> {
        let ours = std::mem::replace(&mut self.written, false) && seen == self.ours;
        Step::Off { why: "switched off", restore: ours.then_some(self.vanilla) }
    }
}

/// The sizes of new video memory blocks: two buffer pools and the large textures (128, 128, 256 MB). Making a block
/// stops the thread that asks for it for about 0.1 ms per MB (measured on this PC: 12, 24 and, for 64 MB, 7 ms). The
/// small-texture pool (32 MB) stays as it is. No single object placed in a block is larger than 8 MB.
pub const BLOCKS: [u32; 3] = [0x0800_0000, 0x0800_0000, 0x1000_0000];
pub const SMALL_BLOCKS: [u32; 3] = [0x0400_0000; 3];

/// The pipeline store's clean-up: over this many pipelines, those unused for this many frames go, this many looked at
/// per frame. At 60 fps the ages are 200, 100 and 50 seconds, at 120 half of that; coming back to an area then builds
/// them again in the middle of drawing.
pub const PIPELINES: [u32; 9] = [500, 12_000, 4, 600, 6_000, 8, 700, 3_000, 16];
/// Six times as long. The steps stay, so a store that grows without end is still cleaned.
pub const KEPT_PIPELINES: [u32; 9] = [500, 72_000, 4, 600, 36_000, 8, 700, 18_000, 16];

/// The ray-tracing quality rows as (distance, occlusion rays): High is x1 and x1 (110 m, 4 rays). The others are left
/// alone: off, Low, Medium, Max.
pub const RAYS: [u32; 2] = [1.0f32.to_bits(), 1.0f32.to_bits()];
pub const OTHER_RAYS: [[u32; 2]; 4] = [
    [0.8f32.to_bits(), 1.0f32.to_bits()],
    [0.8f32.to_bits(), 0.5f32.to_bits()],
    [0.9f32.to_bits(), 0.5f32.to_bits()],
    [1.0f32.to_bits(), 2.0f32.to_bits()],
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn written_once_kept_and_taken_back() {
        let mut n = Numbers::new(BLOCKS, SMALL_BLOCKS, &[]);
        assert_eq!(n.step(BLOCKS), Step::Write(SMALL_BLOCKS));
        assert_eq!(n.step(SMALL_BLOCKS), Step::Keep);
        assert_eq!(n.undo(SMALL_BLOCKS), Step::Off { why: "switched off", restore: Some(BLOCKS) });
        assert_eq!(n.undo(SMALL_BLOCKS), Step::Off { why: "switched off", restore: None }, "only once");
        assert_eq!(n.step(BLOCKS), Step::Write(SMALL_BLOCKS), "and on again");
    }

    #[test]
    fn one_foreign_number_ends_it_and_nothing_is_written() {
        for i in 0..PIPELINES.len() {
            let mut seen = PIPELINES;
            seen[i] += 1;
            assert!(matches!(Numbers::new(PIPELINES, KEPT_PIPELINES, &[]).step(seen), Step::Off { restore: None, .. }));
        }
        assert!(matches!(Numbers::new(PIPELINES, KEPT_PIPELINES, &[]).step(KEPT_PIPELINES), Step::Off { .. }), "ours, but not from us");
        let mut n = Numbers::new(BLOCKS, SMALL_BLOCKS, &[]);
        n.step(BLOCKS);
        assert!(matches!(n.undo(BLOCKS), Step::Off { restore: None, .. }), "the game's numbers are back already");
    }

    #[test]
    fn another_quality_level_is_left_alone_and_the_change_back_is_followed() {
        let ours = [0.75f32.to_bits(), 1.0f32.to_bits()];
        let mut n = Numbers::new(RAYS, ours, &OTHER_RAYS);
        assert_eq!(n.step(RAYS), Step::Write(ours));
        assert_eq!(n.step(OTHER_RAYS[2]), Step::Elsewhere);
        assert_eq!(n.step(RAYS), Step::Write(ours));
        assert_eq!(n.step(ours), Step::Keep);
    }

    #[test]
    fn a_tug_of_war_ends() {
        let mut n = Numbers::new(BLOCKS, SMALL_BLOCKS, &[]);
        let writes = (0..200).take_while(|_| matches!(n.step(BLOCKS), Step::Write(_))).count();
        assert_eq!(writes as u32, REWRITES_MAX + 1);
    }

    #[test]
    fn only_the_ages_of_the_clean_up_change() {
        for i in 0..9 {
            assert_eq!(KEPT_PIPELINES[i], PIPELINES[i] * if i % 3 == 1 { 6 } else { 1 });
        }
        assert!(SMALL_BLOCKS.iter().all(|b| *b >= 8 << 20), "every placed object still fits");
    }
}
