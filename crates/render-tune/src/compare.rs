//! Measuring one same-picture change by itself while the owner simply plays alone (pure): it is switched on and off in
//! blocks of 20 seconds, the frames of both are compared, and after enough pairs it ends with the better state kept.
//!
//! What a pair gives is the difference between two blocks that follow each other, so slow changes of the scene cancel;
//! the order turns round from pair to pair (on-off, off-on). The graphics card's time per real frame counts even while
//! the frame limiter holds the frame rate. One walk from a cave into a forest spoils one pair: the middle value of all
//! pairs is used, not the mean.

const BLOCK_S: f64 = 20.0;
/// Frames right after a switch belong to neither side (the card is up to two frames behind).
const SETTLE_S: f64 = 1.0;
/// Alone in the world this long before a pair starts.
const QUIET_S: f64 = 5.0;
const PAIRS_MIN: usize = 8;
const PAIRS_MAX: usize = 24;
/// A block with fewer frames says nothing.
const FRAMES_MIN: u32 = 200;
/// Milliseconds a real frame has to get worse before the change is dropped for it.
const WORSE_MS: f32 = 0.05;

/// The middle of one block, per real frame in ms.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Side {
    card: Option<f32>,
    work: f32,
    period: f32,
}

#[derive(Clone, Copy, Debug)]
struct Pair {
    on: Side,
    off: Side,
}

/// The block being measured.
#[derive(Clone, Copy, Debug)]
struct Block {
    on: bool,
    second: bool,
    /// When the switch was made; `None` until the counters were read at the end of the settling time.
    switched: f64,
    from: Option<Option<f64>>,
    frames: u32,
    work: f64,
    period: f64,
}

/// What the caller has to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    Nothing,
    /// Switch the change on or off.
    Set(bool),
    /// Finished: leave it on or off for good, and write the line.
    End { keep: bool, line: String },
}

#[derive(Debug)]
pub struct Compare {
    name: &'static str,
    pairs: Vec<Pair>,
    block: Option<Block>,
    first: Option<Side>,
    quiet_since: Option<f64>,
    broken: u32,
    done: bool,
}

impl Compare {
    pub fn new(name: &'static str) -> Self {
        Self { name, pairs: Vec::new(), block: None, first: None, quiet_since: None, broken: 0, done: false }
    }

    /// One counted frame, in ms.
    pub fn frame(&mut self, period: f32, work: f32) {
        if let Some(b) = self.block.as_mut().filter(|b| b.from.is_some()) {
            b.frames += 1;
            b.period += period as f64;
            b.work += work as f64;
        }
    }

    /// Often, at `now` seconds. `may`: alone in the world and the change works. `card`: ms the card has been busy for
    /// this process so far, asked for only when it is needed.
    pub fn step(&mut self, now: f64, may: bool, card: impl FnOnce() -> Option<f64>) -> Do {
        if self.done {
            return Do::Nothing;
        }
        if !may {
            self.quiet_since = None;
            self.first = None;
            // A change that was off for a block comes back at once.
            let was = self.block.take();
            self.broken += was.is_some() as u32;
            return if was.is_some_and(|b| !b.on) { Do::Set(true) } else { Do::Nothing };
        }
        let quiet = *self.quiet_since.get_or_insert(now);
        let Some(b) = &mut self.block else {
            if now - quiet < QUIET_S {
                return Do::Nothing;
            }
            return self.start(now, self.pairs.len().is_multiple_of(2), false);
        };
        if b.from.is_none() {
            if now - b.switched >= SETTLE_S {
                b.from = Some(card());
            }
            return Do::Nothing;
        }
        if now - b.switched < SETTLE_S + BLOCK_S {
            return Do::Nothing;
        }
        let b = *b;
        if b.frames < FRAMES_MIN {
            // Menus or a load: this pair says nothing, the next try starts with the same side.
            self.broken += 1;
            self.first = None;
            return self.start(now, self.pairs.len().is_multiple_of(2), false);
        }
        let n = b.frames as f64;
        let busy = match (b.from.flatten(), card()) {
            (Some(from), Some(to)) if to > from => Some(((to - from) / n) as f32),
            _ => None,
        };
        let side = Side { card: busy, work: (b.work / n) as f32, period: (b.period / n) as f32 };
        let Some(first) = self.first.take() else {
            self.first = Some(side);
            return self.start(now, !b.on, true);
        };
        self.pairs.push(if b.on { Pair { on: side, off: first } } else { Pair { on: first, off: side } });
        if let Some(end) = self.end() {
            self.done = true;
            self.block = None;
            return end;
        }
        // The next pair starts with the side this one ended with.
        self.start(now, b.on, false)
    }

    fn start(&mut self, now: f64, on: bool, second: bool) -> Do {
        self.block = Some(Block { on, second, switched: now, from: None, frames: 0, work: 0.0, period: 0.0 });
        Do::Set(on)
    }

    /// Enough pairs for a verdict?
    fn end(&self) -> Option<Do> {
        let n = self.pairs.len();
        if n < PAIRS_MIN {
            return None;
        }
        let by = |f: fn(&Side) -> Option<f32>| -> Option<(f32, f32)> {
            let gains: Vec<f32> = self.pairs.iter().filter_map(|p| Some(f(&p.off)? - f(&p.on)?)).collect();
            (gains.len() >= PAIRS_MIN).then(|| middle(&gains))
        };
        let card = by(|s| s.card);
        let work = by(|s| Some(s.work)).unwrap_or_default();
        let period = by(|s| Some(s.period)).unwrap_or_default();
        // The card's own time decides; without it the frame's.
        let (gain, error) = card.unwrap_or(period);
        if n < PAIRS_MAX && gain.abs() <= 4.0 * error {
            return None;
        }
        let keep = !(gain < -WORSE_MS && gain.abs() > 2.0 * error);
        let mean = |f: fn(&Pair) -> Option<f32>| -> f32 {
            let v: Vec<f32> = self.pairs.iter().filter_map(f).collect();
            v.iter().sum::<f32>() / v.len().max(1) as f32
        };
        let card_text = match card {
            Some((g, e)) => format!(
                "graphics card {:.2} ms a frame with it, {:.2} without, gain {g:.2} (+-{e:.2})",
                mean(|p| p.on.card),
                mean(|p| p.off.card)
            ),
            None => "graphics card time not readable".into(),
        };
        let verdict = if gain.abs() <= 2.0 * error {
            "no measurable difference"
        } else if gain > 0.0 {
            "faster with it"
        } else {
            "slower with it"
        };
        let line = format!(
            "compared: {}, {n} pairs of {BLOCK_S:.0} s ({} broken off): {card_text}; work without the limiter's wait {:.2} / {:.2} ms, gain {:.2} (+-{:.2}); real frame {:.2} / {:.2} ms, gain {:.2} (+-{:.2}); {verdict}; {} for the rest of this run",
            self.name,
            self.broken,
            mean(|p| Some(p.on.work)),
            mean(|p| Some(p.off.work)),
            work.0,
            work.1,
            mean(|p| Some(p.on.period)),
            mean(|p| Some(p.off.period)),
            period.0,
            period.1,
            if keep { "it stays on" } else { "it stays OFF" }
        );
        Some(Do::End { keep, line })
    }

    /// Where it stands, for the summary.
    pub fn progress(&self) -> Option<String> {
        if self.done {
            return None;
        }
        let what = match &self.block {
            Some(b) if b.second => "second half of a pair",
            Some(_) => "first half of a pair",
            None => "waiting (only alone in the world)",
        };
        Some(format!("comparing {}: {} of at least {PAIRS_MIN} pairs, {what}", self.name, self.pairs.len()))
    }
}

/// The middle value and its uncertainty (one standard error, from the spread around the middle).
fn middle(values: &[f32]) -> (f32, f32) {
    let median = |mut v: Vec<f32>| -> f32 {
        v.sort_by(f32::total_cmp);
        let n = v.len();
        if n == 0 { 0.0 } else if n % 2 == 1 { v[n / 2] } else { (v[n / 2 - 1] + v[n / 2]) * 0.5 }
    };
    let m = median(values.to_vec());
    let spread = 1.4826 * median(values.iter().map(|v| (v - m).abs()).collect());
    // Never zero: the readings themselves are not finer than this.
    (m, (1.2533 * spread / (values.len().max(1) as f32).sqrt()).max(0.01))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Plays with a card that takes `on` / `off` ms a frame, plus a scene that changes; returns the end and what was
    /// switched. The change starts switched on, as in the game.
    fn play(on: f64, off: f64, scene: impl Fn(f64) -> f64, may: impl Fn(f64) -> bool) -> (Option<Do>, Vec<bool>, f64) {
        let mut c = Compare::new("test");
        let (mut now, mut busy, mut state, mut switched) = (0.0f64, 0.0f64, true, Vec::new());
        while now < 3_000.0 {
            now += 1.0 / 60.0;
            busy += scene(now) + if state { on } else { off };
            c.frame(16.7, 9.0);
            match c.step(now, may(now), || Some(busy)) {
                Do::Nothing => {}
                Do::Set(s) => {
                    state = s;
                    switched.push(s);
                }
                end => return (Some(end), switched, now),
            }
        }
        (None, switched, now)
    }

    #[test]
    fn a_clear_gain_is_found_and_kept() {
        let (end, switched, now) = play(2.3, 5.9, |t| 6.0 + (t / 40.0).sin(), |_| true);
        let Some(Do::End { keep, line }) = end else { panic!("no end") };
        assert!(keep && line.contains("faster with it") && line.contains("8 pairs"), "{line}");
        assert!(line.contains("gain 3."), "{line}");
        assert!(now < 400.0);
        // on-off, off-on, ...: both sides equally often first.
        assert_eq!(&switched[..5], &[true, false, false, true, true]);
    }

    #[test]
    fn a_loss_switches_it_off() {
        let Some(Do::End { keep, line }) = play(7.0, 6.0, |_| 1.0, |_| true).0 else { panic!() };
        assert!(!keep && line.contains("stays OFF"), "{line}");
    }

    #[test]
    fn no_difference_keeps_it_after_all_pairs() {
        let noise = |t: f64| 5.0 + (t * 0.7).sin() * 0.5;
        let Some(Do::End { keep, line }) = play(3.0, 3.0, noise, |_| true).0 else { panic!() };
        assert!(keep && line.contains("24 pairs"), "{line}");
    }

    #[test]
    fn a_few_scene_changes_do_not_turn_the_verdict() {
        // Every 200 s the scene doubles for 25 s.
        let walk = |t: f64| if t % 200.0 < 25.0 { 12.0 } else { 6.0 };
        let Some(Do::End { keep, line }) = play(2.3, 5.9, walk, |_| true).0 else { panic!() };
        assert!(keep && line.contains("faster"), "{line}");
    }

    #[test]
    fn a_partner_ends_the_block_and_the_change_comes_back() {
        let mut c = Compare::new("test");
        assert_eq!(c.step(0.0, true, || None), Do::Nothing);
        assert_eq!(c.step(6.0, true, || None), Do::Set(true));
        c.step(7.5, true, || Some(0.0));
        (0..1_300).for_each(|_| c.frame(16.0, 9.0));
        assert_eq!(c.step(28.0, true, || Some(9_000.0)), Do::Set(false));
        assert_eq!(c.step(30.0, false, || None), Do::Set(true), "never left off beside somebody else");
        assert_eq!(c.step(31.0, false, || None), Do::Nothing);
        assert_eq!(c.step(33.0, true, || None), Do::Nothing, "quiet first");
        assert!(c.pairs.is_empty() && c.progress().unwrap().contains("waiting"));
        assert_eq!(play(1.0, 2.0, |_| 1.0, |t| t % 30.0 < 20.0).0, None, "never alone long enough: never an end");
    }

    #[test]
    fn blocks_without_frames_are_done_again() {
        let mut c = Compare::new("test");
        c.step(0.0, true, || None);
        c.step(6.0, true, || None);
        c.step(8.0, true, || Some(0.0));
        assert_eq!(c.step(28.0, true, || Some(1.0)), Do::Set(true));
        assert!(c.first.is_none() && c.broken == 1);
    }

    #[test]
    fn the_middle_ignores_one_wild_value() {
        let (m, e) = middle(&[1.0, 1.1, 0.9, 1.0, 1.05, 0.95, 1.0, 50.0]);
        assert!((m - 1.0).abs() < 0.03 && e < 0.1, "{m} {e}");
        assert_eq!(middle(&[]).0, 0.0);
    }
}
