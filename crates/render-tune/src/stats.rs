//! Percentiles without keeping every frame (pure).

/// Times up to 100 ms in steps of 0.05 ms, longer ones in one last bucket with their maximum.
#[derive(Clone, Debug)]
pub struct Spread {
    buckets: Box<[u32]>,
    count: u32,
    sum: f64,
    max: f32,
}

const STEP: f32 = 0.05;
const BUCKETS: usize = 2000;

impl Default for Spread {
    fn default() -> Self {
        Self { buckets: vec![0; BUCKETS + 1].into_boxed_slice(), count: 0, sum: 0.0, max: 0.0 }
    }
}

impl Spread {
    pub fn add(&mut self, ms: f32) {
        if !ms.is_finite() || ms < 0.0 {
            return;
        }
        self.buckets[((ms / STEP) as usize).min(BUCKETS)] += 1;
        self.count += 1;
        self.sum += ms as f64;
        self.max = self.max.max(ms);
    }

    pub fn count(&self) -> u32 {
        self.count
    }

    pub fn max(&self) -> f32 {
        self.max
    }

    pub fn mean(&self) -> f32 {
        if self.count == 0 { 0.0 } else { (self.sum / self.count as f64) as f32 }
    }

    /// The time that `share` (0 to 1) of the frames stay at or under; the middle of its bucket.
    pub fn at(&self, share: f32) -> f32 {
        if self.count == 0 {
            return 0.0;
        }
        let wanted = ((self.count as f64 * share as f64).ceil() as u64).clamp(1, self.count as u64);
        let mut seen = 0u64;
        for (i, n) in self.buckets.iter().enumerate() {
            seen += *n as u64;
            if seen >= wanted {
                return if i == BUCKETS { self.max } else { ((i as f32 + 0.5) * STEP).min(self.max) };
            }
        }
        self.max
    }

    /// The share of frames over `ms`.
    pub fn over(&self, ms: f32) -> f32 {
        if self.count == 0 {
            return 0.0;
        }
        let from = (((ms / STEP) as usize) + 1).min(BUCKETS);
        self.buckets[from..].iter().map(|n| *n as u64).sum::<u64>() as f32 / self.count as f32
    }

    /// `p50/p95/p99/max`, two decimals.
    pub fn line(&self) -> String {
        format!("{:.2}/{:.2}/{:.2}/{:.2}", self.at(0.5), self.at(0.95), self.at(0.99), self.max)
    }

    /// `p50/p95`.
    pub fn short(&self) -> String {
        format!("{:.2}/{:.2}", self.at(0.5), self.at(0.95))
    }
}

/// A running typical value that a single spike cannot move.
#[derive(Clone, Copy, Debug, Default)]
pub struct Typical {
    value: f32,
    seen: u32,
}

impl Typical {
    pub fn add(&mut self, ms: f32) {
        if !ms.is_finite() {
            return;
        }
        if self.seen < 30 {
            // The plain mean at first; a loading frame in it fades with the rest.
            self.value += (ms - self.value) / (self.seen + 1) as f32;
        } else {
            let near = ms.clamp(self.value * 0.5 - 0.5, self.value * 1.5 + 0.5);
            self.value += (near - self.value) * 0.03;
        }
        self.seen = self.seen.saturating_add(1);
    }

    pub fn get(&self) -> f32 {
        self.value
    }

    /// Enough frames to compare one against it.
    pub fn ready(&self) -> bool {
        self.seen >= 120
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentiles_of_a_known_spread() {
        let mut s = Spread::default();
        for i in 1..=100 {
            s.add(i as f32 * 0.1);
        }
        assert!((s.at(0.5) - 5.0).abs() <= 0.06, "{}", s.at(0.5));
        assert!((s.at(0.95) - 9.5).abs() <= 0.06);
        assert_eq!(s.max(), 10.0);
        assert!((s.mean() - 5.05).abs() < 1e-3);
        assert!((s.over(9.0) - 0.1).abs() < 0.011);
        let empty = Spread::default();
        assert_eq!((empty.count(), empty.at(0.5), empty.max(), empty.over(1.0)), (0, 0.0, 0.0, 0.0));
    }

    #[test]
    fn long_frames_keep_their_maximum_and_nonsense_is_dropped() {
        let mut s = Spread::default();
        s.add(350.0);
        s.add(f32::NAN);
        s.add(-1.0);
        assert_eq!(s.count(), 1);
        assert_eq!(s.at(0.5), 350.0);
    }

    #[test]
    fn the_typical_value_ignores_a_spike_and_follows_a_change() {
        let mut t = Typical::default();
        for _ in 0..200 {
            t.add(10.0);
        }
        t.add(500.0);
        assert!(t.get() < 10.3);
        for _ in 0..600 {
            t.add(20.0);
        }
        assert!((t.get() - 20.0).abs() < 0.5, "{}", t.get());
    }
}
