//! A flag that flips without end says nothing worth sending each time (docs/plans/2026-12-28/13, Review; PORT item 199).
//!
//! Live, host 2026-12-07: two common events of the game itself switched one flag on and off about eight times a second for 84 s,
//! then for 141 s. A story flag is no longer learned as temporary after its second "on", so nothing else would stop such a pair.
//! Here the first few changes go out, then the flag is held until it has been quiet, and its last state goes out once.

use std::collections::HashMap;

/// Changes of one flag that go out within [`WINDOW_MS`]. A talk that opens its menu again and again stays below it.
pub const MOST: u32 = 6;
pub const WINDOW_MS: u64 = 10_000;
/// A held flag that has not changed for this long is quiet.
pub const QUIET_MS: u64 = 5_000;
/// Flags remembered before the old ones are dropped.
const ROOM: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Say {
    Send,
    /// The change that begins the hold (said once).
    HeldFirst,
    Held,
}

#[derive(Clone, Copy, Debug)]
struct Flag {
    since: u64,
    last: u64,
    n: u32,
    held: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Flutter {
    flags: HashMap<u32, Flag>,
}

impl Flutter {
    /// The flag `id` changed at `now` (ms): whether the change goes out.
    pub fn change(&mut self, id: u32, now: u64) -> Say {
        if self.flags.len() >= ROOM {
            self.flags.retain(|_, f| f.held || now.saturating_sub(f.since) <= WINDOW_MS);
        }
        let f = self.flags.entry(id).or_insert(Flag { since: now, last: now, n: 0, held: false });
        f.last = now;
        if f.held {
            return Say::Held;
        }
        if now.saturating_sub(f.since) > WINDOW_MS {
            (f.since, f.n) = (now, 0);
        }
        f.n += 1;
        if f.n <= MOST {
            return Say::Send;
        }
        f.held = true;
        Say::HeldFirst
    }

    /// The held flags that are quiet now, in id order: the caller sends each one's state as it is.
    pub fn quiet(&mut self, now: u64) -> Vec<u32> {
        let mut ids: Vec<u32> =
            self.flags.iter().filter(|(_, f)| f.held && now.saturating_sub(f.last) >= QUIET_MS).map(|(id, _)| *id).collect();
        for id in &ids {
            self.flags.remove(id);
        }
        ids.sort_unstable();
        ids
    }

    /// The session is over.
    pub fn clear(&mut self) {
        self.flags.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The host's 2026-12-07 run: on, off 33 ms later, on again 84 ms after that, 84 s long.
    #[test]
    fn a_flag_that_flips_for_a_minute_costs_a_handful_of_messages() {
        let mut f = Flutter::default();
        let (mut sent, mut said, mut now) = (0, 0, 0);
        while now < 84_000 {
            for at in [now, now + 33] {
                match f.change(4_899, at) {
                    Say::Send => sent += 1,
                    Say::HeldFirst => said += 1,
                    Say::Held => {}
                }
            }
            assert!(f.quiet(now + 33).is_empty());
            now += 117;
        }
        assert_eq!((sent, said), (MOST, 1));
        assert!(f.quiet(now + 2_000).is_empty(), "not quiet for long enough");
        assert_eq!(f.quiet(now + QUIET_MS), vec![4_899]);
        assert!(f.quiet(now + 60_000).is_empty(), "said once");
        assert_eq!(f.change(4_899, now + 60_000), Say::Send);
    }

    #[test]
    fn a_talk_that_sets_a_flag_now_and_then_is_never_held() {
        let mut f = Flutter::default();
        for k in 0..200 {
            assert_eq!(f.change(10_009_549, k * 2_100), Say::Send, "{k}");
            // Another flag does not count for it.
            assert_ne!(f.change(1_042_379_208, k * 2_100), Say::Held);
        }
        assert!(f.quiet(u64::MAX).is_empty());
    }
}
