//! R1, the far shadow jump (pure): the three values that decide when the stored sun shadows beyond 160 m are redrawn.
//!
//! The scene keeps the old sun direction for those shadows until the sun has turned 1 degree (160-900 m) or 2 degrees
//! (900 m and beyond), or until 300 frames have passed (0x141AE89D0; the values are set by 0x140CCDE20 through
//! 0x141AE7F10). At 60 fps the 300 frames win: one visible jump every five seconds. Smaller angles and a shorter age
//! make many small steps of it. The age is counted in frames, so it follows the real frame rate here.
//! In cutscenes the game sets its own fine values (0.1 degree, 30 frames) and puts the play values back afterwards.

/// The values as they sit in the scene: the age in frames, then the four angle limits in radians (bit patterns, so
/// "exactly the game's" means exactly that).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Values {
    pub age: i32,
    /// 0-32 m and 32-160 m (never changed here, only recognised), 160-900 m, 900-4000 m.
    pub angle: [u32; 4],
}

/// One degree in radians, as the game's constant rounds it.
const DEGREE: f32 = f32::from_bits(0x3C8E_FA35);
const FINE: u32 = 0x3AE4_C388;
/// The play values: 0.05 / 0.1 / 1 / 2 degrees, 300 frames.
pub const VANILLA: Values = Values { age: 300, angle: [0x3A64_C388, FINE, 0x3C8E_FA35, 0x3D0E_FA35] };
/// The cutscene values: 0.1 degree everywhere, 30 frames.
pub const CUTSCENE: Values = Values { age: 30, angle: [FINE; 4] };

/// What we want.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wish {
    pub max_age_seconds: f32,
    pub near_degrees: f32,
    pub far_degrees: f32,
}

impl Wish {
    /// The values for this frame rate. The age stays between 15 frames (a refresh itself takes 7) and the game's 300.
    pub fn values(&self, fps: f32) -> Values {
        let fps = if fps.is_finite() { fps.clamp(20.0, 360.0) } else { 60.0 };
        Values {
            age: ((self.max_age_seconds * fps).round() as i32).clamp(15, VANILLA.age),
            angle: [
                VANILLA.angle[0],
                VANILLA.angle[1],
                (self.near_degrees * DEGREE).to_bits(),
                (self.far_degrees * DEGREE).to_bits(),
            ],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Keep,
    /// The game's cutscene values are in: it will put the play values back itself.
    Cutscene,
    Write(Values),
    Off { why: &'static str, restore: Option<Values> },
}

/// The fix's memory: what we wrote last.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fix {
    ours: Option<Values>,
}

impl Fix {
    /// One look at the scene's values. `fps` is the real frame rate, `None` while it is not known (loading, menus).
    pub fn step(&mut self, seen: Values, wish: &Wish, fps: Option<f32>) -> Step {
        if seen == CUTSCENE {
            return Step::Cutscene;
        }
        let ours = self.ours == Some(seen);
        if !ours && seen != VANILLA {
            // One wrong value: put back nothing, because none of it is known to be ours.
            return Step::Off { why: "neither the game's values nor ours", restore: None };
        }
        let want = wish.values(fps.unwrap_or(60.0));
        // A new frame rate has to be worth it: the age is rewritten when it is off by more than a tenth.
        let close = (want.age - seen.age).abs() * 10 <= seen.age;
        if ours && (fps.is_none() || close) {
            return Step::Keep;
        }
        self.ours = Some(want);
        Step::Write(want)
    }

    pub fn undo(&mut self, seen: Values) -> Step {
        let ours = self.ours.take() == Some(seen);
        Step::Off { why: "switched off", restore: ours.then_some(VANILLA) }
    }
}

/// The angle between two sun directions in degrees (the visible size of one jump). `None` for anything but two
/// directions.
pub fn jump_degrees(a: [f32; 3], b: [f32; 3]) -> Option<f32> {
    let len = |v: [f32; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    let (la, lb) = (len(a), len(b));
    if !(0.5..2.0).contains(&la) || !(0.5..2.0).contains(&lb) {
        return None;
    }
    let cross = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let dot = a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    // atan2 keeps its precision at the tiny angles this is about; acos does not.
    Some(len(cross).atan2(dot).to_degrees())
}

#[cfg(test)]
mod tests {
    use super::*;

    const WISH: Wish = Wish { max_age_seconds: 1.0, near_degrees: 0.1, far_degrees: 0.2 };

    #[test]
    fn the_games_numbers_are_the_degrees_they_stand_for() {
        let degrees = VANILLA.angle.map(|b| f32::from_bits(b).to_degrees());
        for (got, want) in degrees.iter().zip([0.05, 0.1, 1.0, 2.0]) {
            assert!((got - want).abs() < 1e-4, "{got} {want}");
        }
        assert_eq!((0.05 * DEGREE).to_bits(), VANILLA.angle[0]);
        assert_eq!((0.1 * DEGREE).to_bits(), FINE);
    }

    #[test]
    fn the_age_follows_the_frame_rate() {
        assert_eq!(WISH.values(60.0).age, 60);
        assert_eq!(WISH.values(120.0).age, 120);
        assert_eq!(WISH.values(5.0).age, 20);
        assert_eq!(WISH.values(f32::NAN).age, 60);
        assert_eq!(Wish { max_age_seconds: 5.0, ..WISH }.values(240.0).age, 300);
        assert_eq!(WISH.values(60.0).angle[..2], VANILLA.angle[..2]);
    }

    #[test]
    fn play_cutscene_play() {
        let mut f = Fix::default();
        let Step::Write(ours) = f.step(VANILLA, &WISH, Some(60.0)) else { panic!() };
        assert_eq!(f.step(ours, &WISH, Some(61.0)), Step::Keep);
        assert_eq!(f.step(CUTSCENE, &WISH, Some(30.0)), Step::Cutscene);
        assert_eq!(f.step(VANILLA, &WISH, Some(60.0)), Step::Write(ours), "the game put its play values back");
    }

    #[test]
    fn a_new_frame_rate_moves_only_the_age() {
        let mut f = Fix::default();
        let Step::Write(at60) = f.step(VANILLA, &WISH, Some(60.0)) else { panic!() };
        let Step::Write(at85) = f.step(at60, &WISH, Some(85.0)) else { panic!() };
        assert_eq!(at85.age, 85);
        assert_eq!(at85.angle, at60.angle);
        assert_eq!(f.step(at85, &WISH, None), Step::Keep, "no frame rate known: nothing moves");
    }

    #[test]
    fn one_foreign_value_ends_the_part() {
        let mut f = Fix::default();
        let Step::Write(ours) = f.step(VANILLA, &WISH, Some(60.0)) else { panic!() };
        for seen in [
            Values { age: 299, ..VANILLA },
            Values { age: ours.age, ..VANILLA },
            Values { angle: [0, ours.angle[1], ours.angle[2], ours.angle[3]], ..ours },
        ] {
            assert!(matches!(f.clone().step(seen, &WISH, Some(60.0)), Step::Off { restore: None, .. }), "{seen:?}");
        }
    }

    #[test]
    fn undo_restores_only_what_is_ours() {
        let mut f = Fix::default();
        let Step::Write(ours) = f.step(VANILLA, &WISH, Some(60.0)) else { panic!() };
        assert!(matches!(f.clone().undo(CUTSCENE), Step::Off { restore: None, .. }));
        assert!(matches!(f.undo(ours), Step::Off { restore: Some(VANILLA), .. }));
    }

    #[test]
    fn the_jump_is_the_angle_between_the_directions() {
        let a = [0.0, -1.0, 0.0];
        let r = 0.95f32.to_radians();
        let b = [r.sin(), -r.cos(), 0.0];
        assert!((jump_degrees(a, b).unwrap() - 0.95).abs() < 1e-3);
        assert_eq!(jump_degrees(a, a), Some(0.0));
        assert_eq!(jump_degrees(a, [0.0; 3]), None);
        assert_eq!(jump_degrees(a, [f32::NAN; 3]), None);
    }
}
