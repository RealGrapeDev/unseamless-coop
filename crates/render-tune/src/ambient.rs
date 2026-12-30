//! R1, the dark flicker (pure): when the one byte is written, and what the region list says about its cause.
//!
//! The environment light is drawn box by box. With the manager's byte `+0x658` at 1 (its constructor's value) the game
//! first marks the inside of the 7 nearest boxes in the stencil buffer, which closes those pixels to every other box,
//! and then draws each box's light. A pixel marked for a box whose light does not land on it stays black. With 0 the
//! same two functions draw every box in order without marks, so such a pixel keeps the light of the box below it.
//! Found by static study of 2.7.2.0 (0x141A8E180 builds the list, 0x141A8F890 draws it, both read the byte; only the
//! constructor 0x141A8A380 writes it, as a dword 1). Whether the marks are the cause is not proven: `Finding` counts
//! the one condition the code allows for it.

/// What the fix does with the byte it just read. The game's readers test this byte alone; the next one is another flag
/// (seen 1 in the first live run, 2026-12-29), so it is neither judged nor written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Leave it.
    Keep,
    /// Write this byte.
    Write(u8),
    /// The part is off from now on; `restore` is written back first when the field still holds our value.
    Off { why: &'static str, restore: Option<u8> },
}

/// The game's value and ours.
pub const VANILLA: u8 = 1;
pub const OURS: u8 = 0;
/// How often the game's value may come back before we take it that somebody else owns the field.
const REWRITES_MAX: u32 = 5;

/// The fix's memory.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fix {
    written: bool,
    rewrites: u32,
}

impl Fix {
    /// One look at the field.
    pub fn step(&mut self, seen: u8) -> Step {
        match (seen, self.written) {
            (VANILLA, false) => {
                self.written = true;
                Step::Write(OURS)
            }
            (VANILLA, true) if self.rewrites < REWRITES_MAX => {
                self.rewrites += 1;
                Step::Write(OURS)
            }
            (VANILLA, true) => Step::Off { why: "the game's value keeps coming back: something else writes it", restore: None },
            (OURS, true) => Step::Keep,
            (OURS, false) => Step::Off { why: "already 0 before we touched it: another tool did this", restore: None },
            _ => Step::Off { why: "neither the game's value nor ours", restore: None },
        }
    }

    /// Switched off by the host: put the game's value back if ours is there.
    pub fn undo(&mut self, seen: u8) -> Step {
        let ours = self.written && seen == OURS;
        self.written = false;
        Step::Off { why: "switched off", restore: ours.then_some(VANILLA) }
    }
}

/// One box as the probe reads it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Region {
    pub index: u16,
    /// The game would put it in this frame's list (its textures are not waiting for their data).
    pub listed: bool,
    /// Its diffuse light is wanted / its four volume textures are there.
    pub wants_diffuse: bool,
    pub has_volume: bool,
    /// Its reflection light is wanted / its cube is there.
    pub wants_specular: bool,
    pub has_cube: bool,
    /// The camera's place in the box's own axes, and the box's half size.
    pub local: [f32; 3],
    pub half: [f32; 3],
}

impl Region {
    /// Metres from the camera to the box; 0 inside. `None` when the numbers are no numbers.
    pub fn distance(&self) -> Option<f32> {
        let mut sum = 0.0f32;
        for (l, h) in self.local.iter().zip(self.half.iter()) {
            if !l.is_finite() || !h.is_finite() {
                return None;
            }
            let out = (l.abs() - h.abs()).max(0.0);
            sum += out * out;
        }
        Some(sum.sqrt())
    }

    /// The mark step takes it, but its colour step would draw less than was marked.
    pub fn marked_without_light(&self) -> bool {
        self.listed && ((self.wants_diffuse && !self.has_volume) || (self.wants_specular && !self.has_cube))
    }
}

/// What one look at the whole list says.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Finding {
    pub boxes: usize,
    pub listed: usize,
    /// Boxes the camera is inside, by index.
    pub inside: Vec<u16>,
    /// The nearest boxes that would be marked without their light: index and metres.
    pub dark: Vec<(u16, f32)>,
    /// One of them is among the 7 nearest, which are the only ones the game marks (a box around the camera is
    /// always closed to the boxes below it too).
    pub condition: bool,
}

/// The number of boxes the game marks.
const MARKED: usize = 7;

pub fn look(regions: &[Region]) -> Finding {
    let mut near: Vec<(&Region, f32)> = regions.iter().filter(|r| r.listed).filter_map(|r| r.distance().map(|d| (r, d))).collect();
    near.sort_by(|a, b| a.1.total_cmp(&b.1));
    let inside: Vec<u16> = near.iter().take_while(|(_, d)| *d == 0.0).map(|(r, _)| r.index).collect();
    // The game fills the 7 marks from the boxes around the camera's outside; the ones it stands in come first here.
    let reach = MARKED + inside.len();
    let condition = near.iter().take(reach).any(|(r, _)| r.marked_without_light());
    let dark = near.iter().filter(|(r, _)| r.marked_without_light()).take(4).map(|(r, d)| (r.index, *d)).collect();
    Finding { boxes: regions.len(), listed: near.len(), inside, dark, condition }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_games_value_is_written_once_and_kept() {
        let mut f = Fix::default();
        assert_eq!(f.step(1), Step::Write(0));
        for _ in 0..100 {
            assert_eq!(f.step(0), Step::Keep);
        }
    }

    #[test]
    fn anything_but_the_games_value_is_left_alone() {
        for seen in [2, 0x81, u8::MAX] {
            assert!(matches!(Fix::default().step(seen), Step::Off { restore: None, .. }), "{seen:#x}");
        }
        assert!(matches!(Fix::default().step(0), Step::Off { restore: None, .. }), "someone else's 0 is not ours");
    }

    #[test]
    fn a_value_that_keeps_coming_back_ends_the_part() {
        let mut f = Fix::default();
        for _ in 0..=REWRITES_MAX {
            assert_eq!(f.step(1), Step::Write(0));
        }
        assert!(matches!(f.step(1), Step::Off { .. }));
    }

    #[test]
    fn undo_restores_only_what_is_ours() {
        let mut f = Fix::default();
        assert!(matches!(f.undo(0), Step::Off { restore: None, .. }), "never written");
        f.step(1);
        assert!(matches!(f.clone().undo(7), Step::Off { restore: None, .. }));
        assert!(matches!(f.undo(0), Step::Off { restore: Some(1), .. }));
    }

    fn region(index: u16, x: f32) -> Region {
        Region {
            index,
            listed: true,
            wants_diffuse: true,
            has_volume: true,
            wants_specular: true,
            has_cube: true,
            local: [x, 0.0, 0.0],
            half: [10.0, 10.0, 10.0],
        }
    }

    #[test]
    fn the_condition_needs_a_marked_box_without_light() {
        let mut list: Vec<Region> = (0..12).map(|i| region(i, i as f32 * 20.0)).collect();
        assert_eq!(look(&list).inside, vec![0]);
        assert!(!look(&list).condition);
        list[3].has_volume = false;
        let f = look(&list);
        assert!(f.condition);
        assert_eq!(f.dark, vec![(3, 50.0)]);
        // The same box far down the list is never marked.
        list[3].has_volume = true;
        list[11].has_volume = false;
        assert!(!look(&list).condition);
        assert_eq!(look(&list).dark.len(), 1);
    }

    #[test]
    fn a_box_waiting_for_its_textures_is_not_drawn_and_not_marked() {
        let mut r = region(0, 0.0);
        r.has_volume = false;
        r.listed = false;
        assert!(!look(&[r]).condition);
        r.listed = true;
        r.wants_diffuse = false;
        assert!(!look(&[r]).condition, "no diffuse light wanted: nothing is missing");
        r.local[1] = f32::NAN;
        assert_eq!(look(&[r]).listed, 0);
    }
}
