//! How another player's character follows its network updates on this game: the pure decisions behind the cdylib's
//! `partner_motion.rs` and `net_watch.rs` probes (docs/plans/2026-12-06/04-smooth-partner-movement.md, live switches
//! `smooth_partner` and `smooth_partner_more`).
//!
//! Static analysis of 2.7.2.0 (read-only; addresses and words only): each frame the receiver of a remote character's
//! updates drains its queue and applies only the newest sample, once (`0x1403D6940` calls `0x1403D62B0`). The chase
//! velocity is the error divided by 1.05 x the time since the last applied sample (the manipulator's +0x148: frame time
//! added up after each frame's chase, set to 0 right after an apply). It jumps straight to the target when that time is 0
//! or less, over 2 s, or the implied speed is over 20 m/s. The game was built for about 12 samples a second; at 60 a
//! second (our `fast_sync`) one late sample is a stop and the next a double step, and on Torrent two steps in one frame
//! exceed 20 m/s and snap. Giving the chase a floor of two frames as its time base makes it smooth again.
//!
//! Also here: the side-channel clock (ping and pong texts, the best sample of the last minute) and the event-line
//! budget of the delay probes.

/// The game's own snap rule: a time base above this (seconds) jumps straight to the target.
pub const SNAP_TIME: f32 = 2.0;
/// The chase divides the error by this times the time base.
pub const CHASE_SLACK: f32 = 1.05;
/// The game's own snap rule: an implied speed above this (m/s) jumps straight to the target.
pub const SNAP_SPEED: f32 = 20.0;
/// An enemy copy's chase (the NetAIManipulator's record apply `0x1403D4730`, docs/plans/2026-12-07/03-fast-enemy-sync.md
/// research 4) divides the error by this times its time base (`0x142A2FA88`, 1.1); its speed cap is the character's
/// own (the manipulator's +0xA0, read from a param at its creation), its other snap rules are the player chase's.
pub const ENEMY_CHASE_SLACK: f32 = 1.1;
/// The nominal frame time is clamped to this range (seconds): 60 to 30 frames a second.
pub const FRAME_MIN: f32 = 1.0 / 60.0;
pub const FRAME_MAX: f32 = 1.0 / 30.0;
/// The weight of a new frame time in [`dt_ewma`].
pub const EWMA_ALPHA: f32 = 0.1;
/// A frame time above this (seconds: a load, a hitch) counts as this much in [`dt_ewma`].
pub const EWMA_DT_MAX: f32 = 0.1;

/// The time base the game's chase should use (pure): `t` unchanged when it is not a finite number, is <= 0 or > 2 s
/// (the game's own snap rules decide those) or `frames` is 0 (off); else at least `frames` x the nominal frame time,
/// the frame-time average `dt_ewma` clamped to [1/60, 1/30] s (1/60 when the average is unusable).
pub fn chase_time(t: f32, dt_ewma: f32, frames: u8) -> f32 {
    if frames == 0 || !t.is_finite() || t <= 0.0 || t > SNAP_TIME {
        return t;
    }
    let nominal = if dt_ewma.is_finite() && dt_ewma > 0.0 { dt_ewma.clamp(FRAME_MIN, FRAME_MAX) } else { FRAME_MIN };
    t.max(f32::from(frames) * nominal)
}

/// The next frame-time average (pure): `prev` moved by [`EWMA_ALPHA`] towards `dt` (capped at [`EWMA_DT_MAX`]); a
/// frame time that is not a finite positive number is ignored; an unusable `prev` starts from `dt`.
pub fn dt_ewma(prev: f32, dt: f32) -> f32 {
    if !dt.is_finite() || dt <= 0.0 {
        return prev;
    }
    let dt = dt.min(EWMA_DT_MAX);
    if !prev.is_finite() || prev <= 0.0 {
        return dt;
    }
    prev + EWMA_ALPHA * (dt - prev)
}

/// The window line's bucket of the game's time base at an apply (pure): 1, 2 or 3 (3 or more) frames of `dt_ewma`.
pub fn frames_bucket(t: f32, dt_ewma: f32) -> usize {
    let nominal = if dt_ewma.is_finite() && dt_ewma > 0.0 { dt_ewma.clamp(FRAME_MIN, FRAME_MAX) } else { FRAME_MIN };
    let frames = if t.is_finite() { t / nominal } else { 0.0 };
    if frames < 1.5 {
        1
    } else if frames < 2.5 {
        2
    } else {
        3
    }
}

/// The frame count of the floor for the two live switches (pure): 0 off, 2, or 3 with `more`.
pub fn floor_frames(smooth: bool, more: bool) -> u8 {
    match (smooth, more) {
        (false, _) => 0,
        (true, false) => 2,
        (true, true) => 3,
    }
}

/// docs/plans/2026-12-09/11 decision 3 (`rider_no_snap`): the speed a rider copy's chase may need at most. The game's
/// chase jumps a copy to its target when the implied speed (error / time base) is over [`SNAP_SPEED`]; a rider on an
/// active horse copy gets a time base of at least error / this, so it never snaps.
pub const RIDER_SPEED: f32 = 18.0;

/// A rider copy's chase time base (pure): at least `error` / [`RIDER_SPEED`] (so the implied speed stays under
/// [`SNAP_SPEED`]); an error that would need more than [`SNAP_TIME`] (a real jump), a time base of 0 or less, or a
/// non-finite value is left to the game (its snap).
pub fn rider_time_base(error: f32, t: f32) -> f32 {
    if !t.is_finite() || t <= 0.0 || !error.is_finite() || error <= 0.0 {
        return t;
    }
    let need = error / RIDER_SPEED;
    if need > SNAP_TIME { t } else { t.max(need) }
}

/// docs/plans/2026-12-11/06 item 2 (`ride_pair_pace`): the frames of the one floor a riding partner's rider copy and
/// its horse copy share.
pub const RIDE_PAIR_FRAMES: u8 = 3;

/// The time base of one copy of a riding pair (pure). The game's chases move a copy by error / (slack x time base) a
/// second (the player chase's slack [`CHASE_SLACK`], the enemy chase's [`ENEMY_CHASE_SLACK`]), so a copy whose own slack
/// is `slack_self` gets at least `frames` x the nominal frame time ([`chase_time`]'s) times `slack_other` / `slack_self`:
/// both copies then close the same share of their error each frame. The rider's own floor `error` / [`RIDER_SPEED`]
/// stays (0 for the horse, whose hook has no error). Left to the game (`t` unchanged): a time base that is not a finite
/// number, is <= 0 or over [`SNAP_TIME`]; `frames` 0; a slack that is not a finite positive number; an error that would
/// need more than [`SNAP_TIME`] at [`RIDER_SPEED`] (a real jump, which the game snaps).
pub fn ride_pair_time(t: f32, dt_ewma: f32, frames: u8, slack_self: f32, slack_other: f32, error: f32) -> f32 {
    if frames == 0 || !t.is_finite() || t <= 0.0 || t > SNAP_TIME {
        return t;
    }
    if !(slack_self.is_finite() && slack_self > 0.0 && slack_other.is_finite() && slack_other > 0.0) {
        return t;
    }
    let need = if error.is_finite() && error > 0.0 { error / RIDER_SPEED } else { 0.0 };
    if need > SNAP_TIME {
        return t;
    }
    let nominal = if dt_ewma.is_finite() && dt_ewma > 0.0 { dt_ewma.clamp(FRAME_MIN, FRAME_MAX) } else { FRAME_MIN };
    t.max(f32::from(frames) * nominal * slack_other / slack_self).max(need)
}

/// The riding line's bucket of the gap between two applies of the ridden horse's 0x04 records (pure): 0 under 25 ms
/// (every frame at 60 a second), 1 under 50 ms, 2 under 100 ms, 3 longer.
pub fn ride_gap_bucket(gap_ms: u64) -> usize {
    match gap_ms {
        0..25 => 0,
        25..50 => 1,
        50..100 => 2,
        _ => 3,
    }
}

/// The rider copy's offset on its horse copy (pure): `rider - horse` as (fore-aft along the level direction of
/// `forward`, sideways (positive towards +z when heading +x), vertical); `None` when `forward` has no level length or a value
/// is not finite. Y is up, as in the game's positions.
pub fn ride_offset(rider: [f32; 3], horse: [f32; 3], forward: [f32; 3]) -> Option<[f32; 3]> {
    let len = forward[0].hypot(forward[2]);
    if !len.is_finite() || len < 1e-4 {
        return None;
    }
    let (fx, fz) = (forward[0] / len, forward[2] / len);
    let d = [rider[0] - horse[0], rider[1] - horse[1], rider[2] - horse[2]];
    let out = [d[0] * fx + d[2] * fz, d[2] * fx - d[0] * fz, d[1]];
    out.iter().all(|v| v.is_finite()).then_some(out)
}

/// A running mean and spread (standard deviation) of samples, for the riding pair line (pure).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct MeanSpread {
    n: u32,
    sum: f64,
    sum_sq: f64,
}

impl MeanSpread {
    /// One sample (a value that is not finite is skipped).
    pub fn add(&mut self, v: f32) {
        if v.is_finite() {
            self.n += 1;
            self.sum += f64::from(v);
            self.sum_sq += f64::from(v) * f64::from(v);
        }
    }

    /// The samples taken.
    pub fn count(&self) -> u32 {
        self.n
    }

    /// (mean, spread), `None` with no sample.
    pub fn get(&self) -> Option<(f32, f32)> {
        if self.n == 0 {
            return None;
        }
        let n = f64::from(self.n);
        let mean = self.sum / n;
        let var = (self.sum_sq / n - mean * mean).max(0.0);
        Some((mean as f32, var.sqrt() as f32))
    }
}

/// A drop of a character's HP between two reads (pure): `Some(amount)` when both reads are real HP values and the second
/// is lower.
pub fn hp_drop(prev: i32, now: i32) -> Option<i32> {
    (prev > 0 && now >= 0 && now < prev).then_some(prev - now)
}

/// The side-channel clock (docs/plans/2026-12-06/04 B2): a guest or host sends a ping with its wall time (ms), the other
/// game answers at once with the ping's time and its own; the round trip with the smallest time of the last minute gives
/// the offset between the two PCs' clocks (the logs' time stamps), within half that round trip.
pub mod clock {
    /// Pings go out this often while another game answers them (ms).
    pub const PING_EVERY_MS: u64 = 10_000;
    /// Unanswered pings after which, while one player of the session never sent a ping or pong (an older build: it logs
    /// one line per unknown word), a game pings only this often (ms).
    pub const PING_QUIET_EVERY_MS: u64 = 300_000;
    pub const PINGS_BEFORE_QUIET: u32 = 3;
    /// Samples older than this are dropped (ms).
    pub const SAMPLE_WINDOW_MS: u64 = 60_000;
    /// A sample's line is written this often (ms).
    pub const LINE_EVERY_MS: u64 = 60_000;
    /// A pong more than this after its ping is not used (ms).
    pub const PONG_MAX_MS: u64 = 5_000;

    /// Whether a ping is due (pure): every [`PING_EVERY_MS`]; while a player of the session has left
    /// [`PINGS_BEFORE_QUIET`] pings unanswered (`silent_tries`, from [`silent_tries`]), every [`PING_QUIET_EVERY_MS`].
    pub fn ping_due(now_ms: u64, last_ping_ms: Option<u64>, silent_tries: u32) -> bool {
        let every = if silent_tries >= PINGS_BEFORE_QUIET { PING_QUIET_EVERY_MS } else { PING_EVERY_MS };
        last_ping_ms.is_none_or(|last| now_ms.saturating_sub(last) >= every)
    }

    /// The most pings one of the session's other players `members` has left unanswered (pure): a player this game heard
    /// a ping or pong from counts 0, whatever the others do; `tries` = the pings sent while it was in the session.
    pub fn silent_tries(
        members: &[u64],
        heard: &std::collections::HashSet<u64>,
        tries: &std::collections::HashMap<u64, u32>,
    ) -> u32 {
        members.iter().filter(|m| !heard.contains(m)).map(|m| tries.get(m).copied().unwrap_or(0)).max().unwrap_or(0)
    }

    /// The other clock minus this one (pure, ms): `t2` read there between `t1` and `t1 + rtt` here.
    pub fn offset_ms(t1: u64, t2: u64, rtt_ms: u64) -> i64 {
        t2 as i64 - (t1 as i64 + (rtt_ms / 2) as i64)
    }

    /// A ping's text (the `who` of its progress word): this game's nonce, so a pong to another game's ping is told apart.
    pub fn ping_text(nonce: u32) -> String {
        format!("{nonce}")
    }

    pub fn parse_ping(who: &str) -> Option<u32> {
        who.trim().parse().ok()
    }

    /// A pong's text: the answering game's wall time (ms), the ping's nonce, and whether the answering game hosts.
    pub fn pong_text(t2: u64, nonce: u32, host: bool) -> String {
        format!("{t2} {nonce} {}", u8::from(host))
    }

    pub fn parse_pong(who: &str) -> Option<(u64, u32, bool)> {
        let mut parts = who.split_whitespace();
        let t2 = parts.next()?.parse().ok()?;
        let nonce = parts.next()?.parse().ok()?;
        let host = match parts.next()? {
            "1" => true,
            "0" => false,
            _ => return None,
        };
        parts.next().is_none().then_some((t2, nonce, host))
    }

    /// The samples of the last minute: (taken at, ms on this game's monotonic clock; offset ms; round trip ms).
    #[derive(Debug, Default, Clone)]
    pub struct Best {
        samples: Vec<(u64, i64, u32)>,
    }

    impl Best {
        pub fn add(&mut self, at_ms: u64, offset: i64, rtt_ms: u32) {
            self.samples.retain(|s| at_ms.saturating_sub(s.0) <= SAMPLE_WINDOW_MS);
            if self.samples.len() >= 64 {
                self.samples.remove(0);
            }
            self.samples.push((at_ms, offset, rtt_ms));
        }

        /// The sample with the smallest round trip of the last minute: (offset, round trip, samples in the window).
        pub fn best(&self, now_ms: u64) -> Option<(i64, u32, usize)> {
            let fresh = self.samples.iter().filter(|s| now_ms.saturating_sub(s.0) <= SAMPLE_WINDOW_MS);
            let n = fresh.clone().count();
            fresh.min_by_key(|s| s.2).map(|s| (s.1, s.2, n))
        }

        /// [`Best::best`]'s sample with its age (ms on the same clock): (offset, round trip, age). Spec 2026-12-07b/04
        /// item 3: the host's forwarded files say how old the clock line's sample is.
        pub fn best_with_age(&self, now_ms: u64) -> Option<(i64, u32, u64)> {
            self.samples
                .iter()
                .filter(|s| now_ms.saturating_sub(s.0) <= SAMPLE_WINDOW_MS)
                .min_by_key(|s| s.2)
                .map(|s| (s.1, s.2, now_ms.saturating_sub(s.0)))
        }
    }
}

/// What one delay-probe event line does (pure): write it, write the one cap line instead, or nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventStep {
    Write,
    Cap,
    Quiet,
    /// One of a boss fight's own caps was reached by this line (once per fight per cap): `what` names the cap, `lines`
    /// its size (docs/plans/2026-12-07c/04-boss-targets-probe.md).
    FightCap { what: &'static str, lines: u32 },
}

/// Event lines per second, per session, animation lines per boss fight, and animation lines outside boss fights per
/// session (docs/plans/2026-12-06/04 B3).
pub const EVENTS_PER_SECOND: u32 = 4;
pub const EVENTS_MAX: u32 = 600;
pub const FIGHT_ANIMS_MAX: u32 = 200;
pub const FIELD_ANIMS_MAX: u32 = 200;
/// HP-drop lines (this player's and the other player's) per boss fight, and all lines of a boss fight together
/// (docs/plans/2026-12-07c/04-boss-targets-probe.md: build 23's fight lines ran out on the session's cap mid-fight).
pub const FIGHT_HP_MAX: u32 = 300;
pub const FIGHT_LINES_MAX: u32 = 800;
/// Outside a boss fight, animation changes are logged this long after an HP drop of this player or the other player
/// (ms): a fight with a field enemy, not every step of a walk.
pub const COMBAT_WINDOW_MS: u64 = 10_000;
/// HP lines' own allowance (docs/plans/2026-12-07/01 P6): a second and a session, apart from [`EVENTS_PER_SECOND`] and
/// [`EVENTS_MAX`], so an HP line is never dropped behind animation lines.
pub const HP_PER_SECOND: u32 = 8;
pub const HP_MAX: u32 = 1000;

/// Which budget an event line uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventKind {
    /// Any other plain line (build 22's HP drops before spec 2026-12-07/01).
    Plain,
    /// An animation change in a boss fight ([`FIGHT_ANIMS_MAX`] per fight).
    FightAnim,
    /// An animation change outside a boss fight, in a combat window ([`FIELD_ANIMS_MAX`] per session).
    FieldAnim,
    /// An HP drop in a boss fight ([`FIGHT_HP_MAX`] per fight, within the fight's [`FIGHT_LINES_MAX`]); its second's
    /// allowance is the HP lines' own [`HP_PER_SECOND`] (spec 2026-12-07/01 P6: never dropped behind animation lines).
    FightHp,
    /// An HP drop outside a boss fight (players, combat-set enemies): [`HP_PER_SECOND`] a second and [`HP_MAX`] a session of
    /// its own (then one cap line), never counted against the other kinds' allowance.
    Hp,
}

impl EventKind {
    /// A boss fight's kind: its own caps per fight, never the session's [`EVENTS_MAX`].
    pub fn in_fight(self) -> bool {
        matches!(self, EventKind::FightAnim | EventKind::FightHp)
    }
}

/// The kind of an HP line (pure; the merge rule of docs/plans/2026-12-07c/README.md): [`EventKind::FightHp`] in a boss
/// fight, [`EventKind::Hp`] outside one. One kind per line, no second fight cap.
pub fn hp_kind(fight: bool) -> EventKind {
    if fight { EventKind::FightHp } else { EventKind::Hp }
}

/// Whether, and under which budget, an animation change is logged (pure): in a boss fight always; else only within
/// [`COMBAT_WINDOW_MS`] after the last HP drop of either player (`last_hit_ms`, the same clock as `now_ms`).
pub fn anim_kind(fight: bool, now_ms: u64, last_hit_ms: Option<u64>) -> Option<EventKind> {
    if fight {
        Some(EventKind::FightAnim)
    } else if last_hit_ms.is_some_and(|h| now_ms.saturating_sub(h) <= COMBAT_WINDOW_MS) {
        Some(EventKind::FieldAnim)
    } else {
        None
    }
}

/// The delay probe's line budget: at most [`EVENTS_PER_SECOND`] a second; outside boss fights [`EVENTS_MAX`] a
/// session (then one cap line) and [`FIELD_ANIMS_MAX`] animation lines. A boss fight's lines ([`EventKind::in_fight`])
/// have their own caps instead, reset by [`EventBudget::fight_started`]: [`FIGHT_ANIMS_MAX`] animation lines,
/// [`FIGHT_HP_MAX`] HP lines and [`FIGHT_LINES_MAX`] lines in all, each cap with one cap line per fight; they neither
/// use nor stop at the session's cap (build 23's fight lines ran out on it mid-fight). HP lines ([`EventKind::FightHp`]
/// and [`EventKind::Hp`]) share their own [`HP_PER_SECOND`] instead of [`EVENTS_PER_SECOND`]; outside a fight they
/// stop at [`HP_MAX`] a session (then one cap line). A new session starts with a new budget (the caller makes one).
#[derive(Debug, Clone, Default)]
pub struct EventBudget {
    second: u64,
    in_second: u32,
    total: u32,
    fight_anims: u32,
    field_anims: u32,
    fight_hp: u32,
    fight_lines: u32,
    /// The fight's cap lines written: animations, HP, all.
    fight_capped: [bool; 3],
    hp_second: u64,
    hp_in_second: u32,
    hp_total: u32,
}

impl EventBudget {
    pub const fn new() -> Self {
        Self {
            second: 0,
            in_second: 0,
            total: 0,
            fight_anims: 0,
            field_anims: 0,
            fight_hp: 0,
            fight_lines: 0,
            fight_capped: [false; 3],
            hp_second: 0,
            hp_in_second: 0,
            hp_total: 0,
        }
    }

    /// A boss fight began: its lines count from 0 under each of its caps.
    pub fn fight_started(&mut self) {
        self.fight_anims = 0;
        self.fight_hp = 0;
        self.fight_lines = 0;
        self.fight_capped = [false; 3];
    }

    /// One line of `kind` at `now_ms` (any monotonic ms).
    pub fn take(&mut self, now_ms: u64, kind: EventKind) -> EventStep {
        if kind.in_fight() {
            return self.take_in_fight(now_ms, kind);
        }
        if kind == EventKind::Hp {
            return self.take_hp(now_ms);
        }
        if self.total > EVENTS_MAX {
            return EventStep::Quiet;
        }
        if self.total == EVENTS_MAX {
            self.total += 1;
            return EventStep::Cap;
        }
        let kind_full = kind == EventKind::FieldAnim && self.field_anims >= FIELD_ANIMS_MAX;
        if !self.per_second(now_ms) || kind_full {
            return EventStep::Quiet;
        }
        self.in_second += 1;
        self.total += 1;
        if kind == EventKind::FieldAnim {
            self.field_anims += 1;
        }
        EventStep::Write
    }

    /// Whether the line fits this second's [`EVENTS_PER_SECOND`] (the counter moves on to `now_ms`'s second).
    fn per_second(&mut self, now_ms: u64) -> bool {
        let second = now_ms / 1000;
        if second != self.second {
            self.second = second;
            self.in_second = 0;
        }
        self.in_second < EVENTS_PER_SECOND
    }

    /// Whether an HP line fits this second's [`HP_PER_SECOND`] (its own counter, moved on to `now_ms`'s second).
    fn hp_per_second(&mut self, now_ms: u64) -> bool {
        let second = now_ms / 1000;
        if second != self.hp_second {
            self.hp_second = second;
            self.hp_in_second = 0;
        }
        self.hp_in_second < HP_PER_SECOND
    }

    /// A boss fight's line: its kind's cap and the fight's total, each with one cap line per fight. An HP line takes its
    /// second from the HP lines' own allowance, an animation line from [`EVENTS_PER_SECOND`].
    fn take_in_fight(&mut self, now_ms: u64, kind: EventKind) -> EventStep {
        let hp = kind == EventKind::FightHp;
        let (slot, used, max, what) = if hp {
            (1, self.fight_hp, FIGHT_HP_MAX, "boss fight HP")
        } else {
            (0, self.fight_anims, FIGHT_ANIMS_MAX, "boss fight animation")
        };
        if self.fight_lines >= FIGHT_LINES_MAX {
            return self.fight_cap(2, "boss fight", FIGHT_LINES_MAX);
        }
        if used >= max {
            return self.fight_cap(slot, what, max);
        }
        if hp {
            if !self.hp_per_second(now_ms) {
                return EventStep::Quiet;
            }
            self.hp_in_second += 1;
            self.fight_hp += 1;
        } else {
            if !self.per_second(now_ms) {
                return EventStep::Quiet;
            }
            self.in_second += 1;
            self.fight_anims += 1;
        }
        self.fight_lines += 1;
        EventStep::Write
    }

    /// The fight cap `slot`'s one line this fight, then quiet.
    fn fight_cap(&mut self, slot: usize, what: &'static str, lines: u32) -> EventStep {
        if std::mem::replace(&mut self.fight_capped[slot], true) {
            EventStep::Quiet
        } else {
            EventStep::FightCap { what, lines }
        }
    }

    /// An HP line outside a boss fight: its own [`HP_PER_SECOND`] and [`HP_MAX`] (then one cap line), nothing taken from
    /// the other kinds.
    fn take_hp(&mut self, now_ms: u64) -> EventStep {
        if self.hp_total > HP_MAX {
            return EventStep::Quiet;
        }
        if self.hp_total == HP_MAX {
            self.hp_total += 1;
            return EventStep::Cap;
        }
        if !self.hp_per_second(now_ms) {
            return EventStep::Quiet;
        }
        self.hp_in_second += 1;
        self.hp_total += 1;
        EventStep::Write
    }
}

/// A model of the game's chase on a 60-a-second link, in our own words, for the tests: a sender at 60 frames a second
/// whose packets leave on 8 ms network ticks, travel 50 ms plus a uniform jitter, and are read on the receiver's own 8 ms
/// ticks; sender frames that send nothing, lost packets, and holes in which every packet is lost. The receiver applies
/// the newest sample once per frame (velocity = error / (1.05 x time base), the 0 / 2 s / 20 m/s snap rules, a distance
/// under 1 mm is no movement), then chases with the frame time and stops at the target.
pub mod model {
    use super::{CHASE_SLACK, ENEMY_CHASE_SLACK, SNAP_SPEED, SNAP_TIME, chase_time};

    const FRAME: f64 = 1.0 / 60.0;
    const NET_TICK: f64 = 0.008;
    const DELAY: f64 = 0.050;
    const SEND_PHASE: f64 = 0.003;
    const SEND_TICK_PHASE: f64 = 0.001;
    const RECV_TICK_PHASE: f64 = 0.005;
    const RECV_PHASE: f64 = 0.011;
    /// The first second (the first snap, the queue filling) is not measured.
    const WARMUP: f64 = 1.0;
    /// Frames this long after a hole's start and after its end are not measured (the receiver sees the hole late).
    const HOLE_BEFORE: f64 = 0.03;
    const HOLE_AFTER: f64 = 0.25;

    #[derive(Debug, Clone)]
    pub struct Setup {
        /// The sender's constant speed (m/s).
        pub speed: f64,
        /// The largest extra one-way delay (ms), uniform from 0.
        pub jitter_ms: f64,
        /// The chance that a sender frame sends nothing.
        pub send_drop: f64,
        /// The chance that a sent packet is lost.
        pub loss: f64,
        /// (start, length) in seconds: every packet sent inside is lost.
        pub holes: Vec<(f64, f64)>,
        pub seconds: f64,
        pub seed: u64,
        /// The floor in frames (0 = the game's own time base, build 21).
        pub frames: u8,
    }

    #[derive(Debug, Clone, Copy, Default)]
    pub struct Outcome {
        /// The spread of the displayed per-frame steps over their mean (measured frames).
        pub cv: f64,
        /// Measured frames whose step is under half the sender's.
        pub short: u32,
        /// Measured frames.
        pub frames: u32,
        /// Jumps to the target after the warm-up (holes included).
        pub snaps: u32,
        /// Jumps to the target in measured frames (outside the holes).
        pub snaps_measured: u32,
        /// The mean display lag behind the sender (ms, measured frames).
        pub lag_ms: f64,
    }

    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> f64 {
            // xorshift64*: good enough for a test model.
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1u64 << 53) as f64
        }
    }

    fn tick_after(t: f64, phase: f64) -> f64 {
        ((t - phase) / NET_TICK).ceil() * NET_TICK + phase
    }

    /// The receiving chase's own numbers and the sender's rate (spec 03: an enemy copy's chase differs from the
    /// player's only in its slack and its speed cap; the game sends 0x04 every 5th frame, fast enemy sync every frame).
    #[derive(Debug, Clone, Copy)]
    pub struct Chase {
        /// The error is divided by this times the time base.
        pub slack: f32,
        /// An implied speed above this (m/s) jumps to the target.
        pub snap_speed: f32,
        /// The sender sends every this many frames (1 = every frame).
        pub send_every: u32,
    }

    impl Chase {
        /// The other player's chase at our `fast_sync` (build 22's model).
        pub const PLAYER: Chase = Chase { slack: CHASE_SLACK, snap_speed: SNAP_SPEED, send_every: 1 };

        /// An enemy copy's chase with the speed cap `snap_speed`, the sender every `send_every` frames.
        pub fn enemy(snap_speed: f32, send_every: u32) -> Chase {
            Chase { slack: ENEMY_CHASE_SLACK, snap_speed, send_every }
        }
    }

    /// [`run_with`] the other player's chase.
    pub fn run(s: &Setup) -> Outcome {
        run_with(s, Chase::PLAYER)
    }

    pub fn run_with(s: &Setup, chase: Chase) -> Outcome {
        let mut rng = Rng(s.seed.max(1));
        // Every packet: (read on the receiver's network tick, sequence, position).
        let mut packets: Vec<(f64, u32, f64)> = Vec::new();
        let sends = (s.seconds / FRAME) as u32;
        for k in (0..sends).step_by(chase.send_every.max(1) as usize) {
            let at = f64::from(k) * FRAME + SEND_PHASE;
            if rng.next() < s.send_drop || rng.next() < s.loss {
                continue;
            }
            if s.holes.iter().any(|&(start, len)| at >= start && at < start + len) {
                continue;
            }
            let arrive = tick_after(at, SEND_TICK_PHASE) + DELAY + rng.next() * s.jitter_ms / 1000.0;
            packets.push((tick_after(arrive, RECV_TICK_PHASE), k, s.speed * at));
        }
        packets.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (mut pos, mut target, mut vel, mut time, mut snap) = (0.0f64, 0.0f64, 0.0f64, 0.0f32, false);
        let mut last_seq: Option<u32> = None;
        let mut next_packet = 0;
        let mut steps: Vec<f64> = Vec::new();
        let mut out = Outcome::default();
        let mut lag_sum = 0.0;
        let measured = |f: f64| {
            f >= WARMUP && !s.holes.iter().any(|&(start, len)| f >= start + HOLE_BEFORE && f < start + len + DELAY + HOLE_AFTER)
        };
        let frames = (s.seconds / FRAME) as u32;
        for j in 0..frames {
            let f = f64::from(j) * FRAME + RECV_PHASE;
            // The newest sample read by this frame, applied once.
            let mut newest: Option<(u32, f64)> = None;
            while next_packet < packets.len() && packets[next_packet].0 <= f {
                let (_, seq, x) = packets[next_packet];
                if last_seq.is_none_or(|l| seq > l) && newest.is_none_or(|(n, _)| seq > n) {
                    newest = Some((seq, x));
                }
                next_packet += 1;
            }
            if let Some((seq, x)) = newest {
                let t = chase_time(time, FRAME as f32, s.frames);
                let err = x - pos;
                if err.abs() < 0.001 {
                    vel = 0.0;
                } else if t <= 0.0 || t > SNAP_TIME || err.abs() / f64::from(t) > f64::from(chase.snap_speed) {
                    snap = true;
                } else {
                    vel = err / (f64::from(chase.slack) * f64::from(t));
                }
                target = x;
                time = 0.0;
                last_seq = Some(seq);
            }
            let before = pos;
            if snap {
                pos = target;
                snap = false;
                if f >= WARMUP {
                    out.snaps += 1;
                }
                if measured(f) {
                    out.snaps_measured += 1;
                }
            } else {
                let remaining = target - pos;
                let step = vel * FRAME;
                pos = if step.abs() >= remaining.abs() || step.signum() != remaining.signum() { target } else { pos + step };
            }
            time += FRAME as f32;
            if measured(f) {
                let step = (pos - before).abs();
                steps.push(step);
                if step < 0.5 * s.speed * FRAME {
                    out.short += 1;
                }
                lag_sum += (s.speed * f - pos) / s.speed;
            }
        }
        out.frames = steps.len() as u32;
        if !steps.is_empty() {
            let n = steps.len() as f64;
            let mean = steps.iter().sum::<f64>() / n;
            let spread = (steps.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / n).sqrt();
            out.cv = if mean > 0.0 { spread / mean } else { 0.0 };
            out.lag_ms = lag_sum / n * 1000.0;
        }
        out
    }
}

/// A partner who flickers between two places after a ride (docs/plans/2026-12-08/03-partners-never-blink-after-a-ride.md,
/// live switches `copy_flip_watch`, `ride_end_resync`, `copy_flip_rebuild`; PORT item 145): the pure decisions.
///
/// Static analysis of 2.7.2.0 (research 1-2): a character's four block words (+0x30 current block, +0x34 the block
/// before it, +0x38 current origin, +0x3C the origin before it) and its chunk position are changed by one step,
/// `0x1403F67E0(chr, ground hit)`, which re-bases the character when the hit's map differs from the one it holds. On a
/// remote copy two callers feed it: the sync reader `0x1404DA000` with the sample's own ground hit, and, while the
/// copy's ride node is in raw state 5 (a rider still linked to its horse), the ride link `0x140479980` with the horse's
/// ground hit, every frame (through the partner lookup `0x1404F0A60`). A ride end that leaves the rider linked to a horse
/// copy standing in another block makes the two callers alternate: one re-base each way per frame.
pub mod flip {
    use std::collections::VecDeque;
    use std::time::Duration;

    /// A frame counts when the copy moved more than this (metres) while this game's own player moved less: a real
    /// origin shift of the map moves both.
    pub const STEP_M: f32 = 10.0;
    /// Counted frames within [`WINDOW`] that make an episode (and, after a correction, "still flipping").
    pub const FRAMES: usize = 6;
    pub const WINDOW: Duration = Duration::from_millis(500);
    /// After a correction, the episode is looked at again this much later.
    pub const RECHECK: Duration = Duration::from_secs(2);
    /// An episode ends after this long without a counted frame.
    pub const QUIET: Duration = Duration::from_secs(1);
    /// A copy is re-synced at most once in this long, and at most [`SESSION_MAX`] times a session.
    pub const COPY_EVERY: Duration = Duration::from_secs(30);
    pub const SESSION_MAX: u32 = 3;
    /// Frames a rider's current block word must disagree with its horse's before the ride link counts as the flip's
    /// second writer.
    pub const WORDS_FRAMES: u32 = 5;
    /// After a ride-end message, a rider copy still linked to its horse this long is unlinked (a normal dismount on a
    /// copy ends well within it), and only within [`RIDE_END_WINDOW`] of the message.
    pub const RIDE_END_SETTLE: Duration = Duration::from_secs(1);
    /// After a dismount start (kind 6, node 5 -> 7) the dismount animation runs on the copy: it is left this long.
    pub const DISMOUNT_SETTLE: Duration = Duration::from_secs(3);
    pub const RIDE_END_WINDOW: Duration = Duration::from_secs(10);
    /// docs/plans/2026-12-09/11 decision 1 (`dismount_waits`): after a dismount start, disagreeing block words count only
    /// this long after it (the copy's measured dismount, its node 7 -> 0, takes about a second), unless the flip watch
    /// sees real flipping. Build 25 unlinked such a rider 75-84 ms in, cutting the jump-off.
    pub const DISMOUNT_MIN: Duration = Duration::from_secs(1);

    /// Whether this frame counts as a flip (pure): the copy stepped more than [`STEP_M`] while this game's own player
    /// stepped less. A non-finite step never counts.
    pub fn flip_frame(copy_step_m: f32, own_step_m: f32) -> bool {
        copy_step_m.is_finite() && own_step_m.is_finite() && copy_step_m > STEP_M && own_step_m < STEP_M
    }

    /// What one frame's note did to the watch.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum FlipNote {
        /// Nothing new.
        Quiet,
        /// The episode begins: [`FRAMES`] counted frames within [`WINDOW`].
        Started,
        /// One more counted frame of a running episode (or one not yet making an episode).
        Counted,
        /// The episode is over (no counted frame for [`QUIET`]); how long it lasted, and whether no counted frame came
        /// after its correction (`corrected`: the correction ended it).
        Ended { lasted: Duration, corrected: bool },
    }

    /// The next step for a flipping copy.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum FlipAction {
        None,
        /// Run the ride-link correction once.
        Correct,
        /// Still flipping [`RECHECK`] after the correction: re-sync the copy.
        Rebuild,
        /// Still flipping, but the copy's or the session's re-syncs are used up.
        GiveUp,
    }

    /// One remote copy's flip episodes (times on any monotonic clock).
    #[derive(Debug, Clone, Default)]
    pub struct FlipWatch {
        counted: VecDeque<Duration>,
        /// The episode's first counted frame (`None`: no episode).
        pub episode_from: Option<Duration>,
        pub last_counted: Option<Duration>,
        /// Counted frames in this episode.
        pub frames: u32,
        pub corrected_at: Option<Duration>,
        pub rebuild_at: Option<Duration>,
        pub gave_up: bool,
        /// The copy's last re-sync (kept across episodes: the per-copy limit).
        pub last_rebuild: Option<Duration>,
    }

    impl FlipWatch {
        /// One frame: `counted` from [`flip_frame`].
        pub fn note(&mut self, counted: bool, now: Duration) -> FlipNote {
            if counted {
                self.counted.push_back(now);
                while self.counted.front().is_some_and(|t| now.saturating_sub(*t) > WINDOW) {
                    self.counted.pop_front();
                }
                self.last_counted = Some(now);
                if self.episode_from.is_some() {
                    self.frames += 1;
                    return FlipNote::Counted;
                }
                if self.counted.len() >= FRAMES {
                    self.episode_from = self.counted.front().copied();
                    self.frames = self.counted.len() as u32;
                    return FlipNote::Started;
                }
                return FlipNote::Counted;
            }
            match (self.episode_from, self.last_counted) {
                (Some(from), Some(last)) if now.saturating_sub(last) >= QUIET => {
                    let corrected = self.corrected_at.is_some_and(|c| last <= c);
                    self.end();
                    FlipNote::Ended { lasted: last.saturating_sub(from), corrected }
                }
                _ => FlipNote::Quiet,
            }
        }

        /// The episode is over (by itself or at a load); the per-copy limit is kept.
        pub fn end(&mut self) {
            *self = Self { last_rebuild: self.last_rebuild, ..Self::default() };
        }

        /// At least [`FRAMES`] counted frames within the last [`WINDOW`].
        pub fn flipping(&self, now: Duration) -> bool {
            self.counted.iter().filter(|t| now.saturating_sub(**t) <= WINDOW).count() >= FRAMES
        }

        /// Records the action taken.
        pub fn mark(&mut self, action: FlipAction, now: Duration) {
            match action {
                FlipAction::None => {}
                FlipAction::Correct => self.corrected_at = Some(now),
                FlipAction::Rebuild => {
                    self.rebuild_at = Some(now);
                    self.last_rebuild = Some(now);
                }
                FlipAction::GiveUp => self.gave_up = true,
            }
        }
    }

    /// The next step for a copy (pure): an episode is corrected once at its start; still flipping [`RECHECK`] later it
    /// is re-synced, at most once per copy in [`COPY_EVERY`] and [`SESSION_MAX`] times a session (`session_used` so far),
    /// else given up (once).
    pub fn flip_action(w: &FlipWatch, now: Duration, session_used: u32) -> FlipAction {
        if w.episode_from.is_none() || w.rebuild_at.is_some() || w.gave_up {
            return FlipAction::None;
        }
        let Some(corrected) = w.corrected_at else { return FlipAction::Correct };
        if now.saturating_sub(corrected) < RECHECK || !w.flipping(now) {
            return FlipAction::None;
        }
        let recent = w.last_rebuild.is_some_and(|t| now.saturating_sub(t) < COPY_EVERY);
        if recent || session_used >= SESSION_MAX { FlipAction::GiveUp } else { FlipAction::Rebuild }
    }

    /// Whether a copy's block words disagree with a block it should hold (pure): its current block (`words[0]`, +0x30)
    /// differs from `sample_block` and has for at least [`WORDS_FRAMES`] frames. An unknown block (-1) never disagrees.
    pub fn words_disagree(words: [u32; 4], sample_block: u32, frames: u32) -> bool {
        sample_block != u32::MAX && words[0] != u32::MAX && words[0] != sample_block && frames >= WORDS_FRAMES
    }

    /// The 0x12 ride message kinds (byte +0x38) as the receive handler `0x140478580` acts on them (static, 2.7.2.0):
    /// 3 mounts (both nodes to 1 / 2 then 3 / 4), 5 finishes the mount (the ride module's +0x19E: a rider node 3 -> 5,
    /// in the saddle), 6 starts the dismount (+0x19F: 5 -> 7), 4 ends the ride (the end request +0x1A0 with both copies
    /// active; with the horse copy parked only the pending pair is cleared).
    pub const KIND_MOUNT: u8 = 3;
    pub const KIND_END: u8 = 4;
    pub const KIND_SADDLED: u8 = 5;
    pub const KIND_DISMOUNT: u8 = 6;

    /// One rider copy's ride messages since its last mount (times on any monotonic clock).
    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    pub struct RideEnds {
        /// The open ride end (`None`: none since the last mount).
        pub end_at: Option<Duration>,
        /// The open end is a dismount start (kind 6 or a node seen in 7), not an end (kind 4).
        pub dismount: bool,
        /// A mount (kind 3 or 5) came after the open end.
        pub mounted_since: bool,
    }

    impl RideEnds {
        /// One ride message (or a node seen dismounting: `KIND_DISMOUNT`). Returns whether a new ride end opened (the
        /// ride-end line is written once per end). A mount and its finish (3, 5) are never an end; an end (4) after a
        /// dismount start keeps the end open and restarts its settle at the end's own (shorter) time.
        pub fn note(&mut self, kind: u8, now: Duration) -> bool {
            match kind {
                KIND_MOUNT | KIND_SADDLED => {
                    self.mounted_since = true;
                    false
                }
                KIND_END | KIND_DISMOUNT => {
                    let dismount = kind == KIND_DISMOUNT;
                    if self.end_at.is_none() || self.mounted_since {
                        *self = Self { end_at: Some(now), dismount, mounted_since: false };
                        return true;
                    }
                    if self.dismount && !dismount {
                        *self = Self { end_at: Some(now), dismount: false, mounted_since: false };
                    }
                    false
                }
                _ => false,
            }
        }

        /// The open end, unless a mount came after it: (when, a dismount start).
        pub fn open(&self) -> Option<(Duration, bool)> {
            self.end_at.filter(|_| !self.mounted_since).map(|t| (t, self.dismount))
        }
    }

    /// A rider copy seen after a ride-end message.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct RideEndView {
        /// Its ride node is still in a rider state (raw 1, 3, 5 or 7).
        pub linked: bool,
        /// Its ride node is in the saddle (raw 5) with its horse copy active: the owner may still ride; never unlinked.
        pub riding: bool,
        /// The open end is a dismount start: [`DISMOUNT_SETTLE`] instead of [`RIDE_END_SETTLE`].
        pub dismount: bool,
        /// Time since the ride-end message.
        pub since_end: Duration,
        /// A mount message came after it.
        pub mounted_since: bool,
        /// A mount is pending on the copy (its pending ride word 5).
        pub pending_mount: bool,
        /// [`words_disagree`] against its horse's block.
        pub disagree: bool,
        /// The flip watch counts this copy as flipping now ([`FlipWatch::flipping`]: steps over [`STEP_M`]).
        pub flipping: bool,
        /// Live switch `dismount_waits`: after a dismount start, disagreeing words wait for [`DISMOUNT_MIN`].
        pub dismount_waits: bool,
    }

    /// Whether the rider is to be unlinked from its horse now (pure): still linked after a ride end, not in the saddle
    /// of an active horse copy, no mount since or pending, within [`RIDE_END_WINDOW`], and either settled
    /// ([`RIDE_END_SETTLE`], [`DISMOUNT_SETTLE`] after a dismount start) or already flipping its words. With
    /// `dismount_waits`, a dismount start's disagreeing words count only after [`DISMOUNT_MIN`] or while the flip watch
    /// sees real flipping (spec 2026-12-09/11 decision 1 and its fallback), so the jump-off plays.
    pub fn ride_end_resync_due(v: &RideEndView) -> bool {
        let settle = if v.dismount { DISMOUNT_SETTLE } else { RIDE_END_SETTLE };
        let disagree = v.disagree && (!v.dismount || !v.dismount_waits || v.since_end >= DISMOUNT_MIN || v.flipping);
        v.linked
            && !v.riding
            && !v.mounted_since
            && !v.pending_mount
            && v.since_end <= RIDE_END_WINDOW
            && (v.since_end >= settle || disagree)
    }

    /// docs/plans/2026-12-09/11 decision 2 (`mount_after_horse`): a remote rider's mount (kind 3) read while its horse
    /// copy was parked waits this long at most for the horse to be active, then the game's own order is put back.
    pub const MOUNT_WAIT_MAX: Duration = Duration::from_secs(1);

    /// The next step for a kept mount (pure).
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum MountStep {
        /// The horse copy is still parked: wait.
        Wait,
        /// The horse copy is active: run the kept mount through the game's own receive.
        Replay,
        /// [`MOUNT_WAIT_MAX`] ran out with the pending pair as the game stored it: nothing to do (build 25's order).
        GiveUp,
        /// [`MOUNT_WAIT_MAX`] ran out with the pending pair cleared (`mount_plays_jump`): it is stored again, so the
        /// game links the pair itself once the horse is active (build 27's order).
        Restore,
        /// The rider or its horse is gone, or the rider is linked already (a new mount or the game's own): forget it.
        Drop,
    }

    /// A kept mount after `since` (pure): `present` = the rider is still in this frame's player set with the same horse,
    /// `linked` = its ride node is in a rider state already, `pair_cleared` = this wait cleared the game's pending pair.
    pub fn mount_wait_step(since: Duration, present: bool, linked: bool, horse_active: bool, pair_cleared: bool) -> MountStep {
        if !present || linked {
            MountStep::Drop
        } else if horse_active {
            MountStep::Replay
        } else if since >= MOUNT_WAIT_MAX {
            if pair_cleared { MountStep::Restore } else { MountStep::GiveUp }
        } else {
            MountStep::Wait
        }
    }

    /// docs/plans/2026-12-11/06 item 3 (`mount_plays_jump`): whether a kept mount clears the game's pending
    /// straight-into-the-saddle pair now (pure). `kept_kind3` = a kept mount waits, not replayed yet, with its horse copy
    /// parked and the pair stored (rider pending 5); `summoned` = horse_watch's summon for this pending mount has run
    /// (the summon is only made while the pair is stored, so the pair is cleared after it, never before).
    pub fn parked_mount_clear(switch_on: bool, kept_kind3: bool, summoned: bool) -> bool {
        switch_on && kept_kind3 && summoned
    }

    /// The mount-wait line's words for a rider linked before the replay (pure): with the pair cleared, something other
    /// than the game's own pending pair linked it.
    pub fn linked_text(pair_cleared: bool) -> &'static str {
        if pair_cleared { "with the pending pair cleared (something else linked it)" } else { "before the replay" }
    }

    /// When a mount's finish (kind 5) read during the wait is run after the replayed mount: as long after it as it came
    /// after the mount (`gap`), so the jump-on plays its length; never sooner than the next frame.
    pub fn saddle_due(since_replay: Duration, gap: Duration) -> bool {
        since_replay >= gap.max(Duration::from_millis(1))
    }

    /// Whether a raw ride node state is a rider's (the game's table `0x142A3F520`: 1, 3, 5 and 7 are the rider's, 2, 4, 6
    /// and 8 the horse's, 0 none).
    pub fn rider_state(raw: i32) -> bool {
        matches!(raw, 1 | 3 | 5 | 7)
    }

    /// F4 (send side): this game's own horse goes out in the 0x04 enemy positions at the game's own pace, not every
    /// frame: in a forced pass it is left out while its last record went out less than this long ago.
    pub const OWN_HORSE_EVERY: Duration = Duration::from_millis(67);

    /// Whether this game's own horse is left out of a 0x04 pass: only a forced pass (fast enemy sync) skips it, and only
    /// while its last record is younger than [`OWN_HORSE_EVERY`]; a horse never sent goes out.
    pub fn own_horse_skip(forced_pass: bool, since_sent: Option<Duration>) -> bool {
        forced_pass && since_sent.is_some_and(|d| d < OWN_HORSE_EVERY)
    }

    /// docs/plans/2026-12-09/11 decision 3 (`rider_no_snap`): while this game's own horse carries its player, the horse
    /// goes out in every forced pass (every frame), so the other game's horse copy (and the rider linked to it) keeps
    /// the receive side's floor; on foot, or with the switch off, F4's pacing ([`own_horse_skip`]) stays.
    pub fn own_horse_paced(rider_no_snap: bool, carrying: bool) -> bool {
        !(rider_no_snap && carrying)
    }

    /// F4 (receive side): another player's horse records come at the game's own pace when the previous one was applied
    /// at least this long ago (a build 25 sender paces its horse at [`OWN_HORSE_EVERY`]; a build 24 sender still sends it
    /// every frame).
    pub const HORSE_PACED: Duration = Duration::from_millis(50);

    /// Whether another player's horse copy is left off the enemy floor for this apply: only when its records arrive at
    /// the game's own pace (the previous apply [`HORSE_PACED`] or more ago, or none yet); a horse sent every frame (a
    /// build 24 peer's fast sync) keeps build 24's floor.
    pub fn remote_horse_floor_off(since_prev_apply: Option<Duration>) -> bool {
        since_prev_apply.is_none_or(|d| d >= HORSE_PACED)
    }

    // ---- docs/plans/2026-12-09b/07-riding-copies-in-place.md (PORT item 176) ----

    /// Decision 2: a step of at least this (metres) can be one half of an alternating flip (build 26's watch needed 10 m
    /// and went blind on the 9.66 m flip of 2026-12-09).
    pub const ALT_STEP_M: f32 = 2.0;
    /// The steps of an alternating flip differ in length by less than this (the live spread was 0.000).
    pub const ALT_SPREAD_M: f32 = 0.1;
    /// Steps in a row that make an alternating flip (all inside [`WINDOW`]).
    pub const ALT_STEPS: usize = 6;
    /// An alternating flip is over only after the copy's steps stay under this for [`ALT_QUIET`].
    pub const ALT_QUIET_M: f32 = 0.5;
    pub const ALT_QUIET: Duration = Duration::from_secs(1);

    /// An alternating flip seen in a copy's positions: how many steps, their mean length and the spread of their lengths.
    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct Flip {
        pub steps: usize,
        pub step_m: f32,
        pub spread_m: f32,
    }

    fn gap(a: [f32; 3], b: [f32; 3]) -> f32 {
        ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
    }

    /// Whether a copy's last positions (oldest first, one a frame, all inside [`WINDOW`]) flip between two spots (pure):
    /// the last [`ALT_STEPS`] steps are each at least [`ALT_STEP_M`], their lengths agree within [`ALT_SPREAD_M`], and
    /// each step comes back to the spot two frames before (within half a step): A-B-A-B. A run, however fast, never
    /// comes back. Non-finite positions never count.
    pub fn alternating_flip(points: &[[f32; 3]]) -> Option<Flip> {
        if points.len() < ALT_STEPS + 1 || points.iter().flatten().any(|v| !v.is_finite()) {
            return None;
        }
        let last = &points[points.len() - (ALT_STEPS + 1)..];
        let steps: Vec<f32> = last.windows(2).map(|w| gap(w[0], w[1])).collect();
        let (lo, hi) = steps.iter().fold((f32::MAX, 0.0f32), |(lo, hi), s| (lo.min(*s), hi.max(*s)));
        if lo < ALT_STEP_M || hi - lo >= ALT_SPREAD_M {
            return None;
        }
        let back = last.windows(3).all(|w| gap(w[0], w[2]) < lo / 2.0);
        back.then(|| Flip { steps: steps.len(), step_m: steps.iter().sum::<f32>() / steps.len() as f32, spread_m: hi - lo })
    }

    /// What one frame's note did to an [`AltWatch`].
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum AltNote {
        Quiet,
        Started,
        Going,
        /// Over: the steps stayed under [`ALT_QUIET_M`] for [`ALT_QUIET`]; how long it lasted.
        Ended { lasted: Duration },
    }

    /// One copy's alternating flips (decision 2): started by [`alternating_flip`], ended only by a quiet second of small
    /// steps (never "by itself" while the steps go on).
    #[derive(Debug, Clone, Default)]
    pub struct AltWatch {
        pub from: Option<Duration>,
        small_since: Option<Duration>,
        pub frames: u32,
    }

    impl AltWatch {
        /// One frame: `flip` from [`alternating_flip`], `step_m` the copy's step this frame.
        pub fn note(&mut self, flip: bool, step_m: f32, now: Duration) -> AltNote {
            let Some(from) = self.from else {
                if flip {
                    self.from = Some(now);
                    self.small_since = None;
                    self.frames = 1;
                    return AltNote::Started;
                }
                return AltNote::Quiet;
            };
            if flip {
                self.frames += 1;
            }
            if step_m.is_finite() && step_m < ALT_QUIET_M {
                let since = *self.small_since.get_or_insert(now);
                if now.saturating_sub(since) >= ALT_QUIET {
                    *self = AltWatch::default();
                    return AltNote::Ended { lasted: now.saturating_sub(from) };
                }
            } else {
                self.small_since = None;
            }
            AltNote::Going
        }
    }

    /// Decision 1: the horse must stand within this of its rider (metres) by [`HORSE_SETTLE`] after the summon.
    pub const HORSE_NEAR_M: f32 = 5.0;
    pub const HORSE_SETTLE: Duration = Duration::from_millis(500);

    /// Whether a summoned horse copy stands too far from its rider to keep the ride (pure): at or after
    /// [`HORSE_SETTLE`], `d` metres at least [`HORSE_NEAR_M`] (or not finite). Earlier checks only log.
    pub fn horse_far(d: f32, since_summon: Duration) -> bool {
        since_summon >= HORSE_SETTLE && (!d.is_finite() || d >= HORSE_NEAR_M)
    }

    /// Where a remote horse copy takes its block from before its summon (decision 1).
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum OriginFrom {
        /// Nothing to do: the horse's block word already matches its rider's.
        Same,
        /// The rider copy's ground (its block word is set and its ground hit is known).
        Rider,
        /// This game's own player's ground (the rider's is unset too).
        OwnPlayer,
        /// No ground known for either: left as it is.
        Unknown,
    }

    /// The source of a horse copy's origin fix (pure): `horse_block` / `rider_block` the copies' current block words
    /// (`u32::MAX` unset), `rider_ground` / `own_ground` whether that character's ground hit resolves.
    pub fn origin_from(horse_block: u32, rider_block: u32, rider_ground: bool, own_ground: bool) -> OriginFrom {
        if horse_block != u32::MAX && horse_block == rider_block {
            OriginFrom::Same
        } else if rider_block != u32::MAX && rider_ground {
            OriginFrom::Rider
        } else if own_ground {
            OriginFrom::OwnPlayer
        } else {
            OriginFrom::Unknown
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chase_time_leaves_zero_negative_and_over_two_seconds_alone() {
        for frames in [2, 3] {
            assert_eq!(chase_time(0.0, 1.0 / 60.0, frames), 0.0);
            assert_eq!(chase_time(-0.5, 1.0 / 60.0, frames), -0.5);
            assert_eq!(chase_time(2.5, 1.0 / 60.0, frames), 2.5);
            assert!(chase_time(f32::NAN, 1.0 / 60.0, frames).is_nan());
            // Exactly 2 s is still the game's chase (its rule is "over 2 s").
            assert_eq!(chase_time(2.0, 1.0 / 60.0, frames), 2.0);
        }
    }

    #[test]
    fn chase_time_floors_to_two_frames_and_clamps_the_frame_time() {
        let one = 1.0 / 60.0;
        assert!((chase_time(one, one, 2) - 2.0 / 60.0).abs() < 1e-6);
        assert!((chase_time(one, one, 3) - 3.0 / 60.0).abs() < 1e-6);
        // A 144 fps average floors to two 60 fps frames; a 20 fps average to two 30 fps frames.
        assert!((chase_time(0.001, 1.0 / 144.0, 2) - 2.0 / 60.0).abs() < 1e-6);
        assert!((chase_time(0.001, 1.0 / 20.0, 2) - 2.0 / 30.0).abs() < 1e-6);
        // An unusable average counts as 60 fps.
        assert!((chase_time(0.001, f32::NAN, 2) - 2.0 / 60.0).abs() < 1e-6);
        assert!((chase_time(0.001, 0.0, 2) - 2.0 / 60.0).abs() < 1e-6);
        // Never lowered.
        assert_eq!(chase_time(0.05, one, 2), 0.05);
    }

    #[test]
    fn twelve_per_second_input_is_untouched() {
        // The game's own rate: one sample every 0.083 s is over two (and three) frames already.
        assert_eq!(chase_time(0.083, 1.0 / 60.0, 2), 0.083);
        assert_eq!(chase_time(0.067, 1.0 / 60.0, 3), 0.067);
    }

    #[test]
    fn frames_zero_is_off() {
        assert_eq!(chase_time(1.0 / 60.0, 1.0 / 60.0, 0), 1.0 / 60.0);
        assert_eq!(chase_time(0.001, 1.0 / 60.0, 0), 0.001);
        assert_eq!(floor_frames(false, false), 0);
        assert_eq!(floor_frames(false, true), 0);
        assert_eq!(floor_frames(true, false), 2);
        assert_eq!(floor_frames(true, true), 3);
    }

    #[test]
    fn dt_ewma_ignores_nan_and_spikes_slowly() {
        let one = 1.0 / 60.0;
        assert_eq!(dt_ewma(one, f32::NAN), one);
        assert_eq!(dt_ewma(one, f32::INFINITY), one);
        assert_eq!(dt_ewma(one, 0.0), one);
        assert_eq!(dt_ewma(one, -1.0), one);
        // An unusable start takes the first frame.
        assert_eq!(dt_ewma(f32::NAN, one), one);
        assert_eq!(dt_ewma(0.0, one), one);
        // A 5 s load hitch moves the average by a tenth of the 0.1 s cap at most.
        let after = dt_ewma(one, 5.0);
        assert!(after > one && after <= one + 0.1 * (0.1 - one) + 1e-6, "{after}");
        // Steady 30 fps converges.
        let mut e = one;
        for _ in 0..200 {
            e = dt_ewma(e, 1.0 / 30.0);
        }
        assert!((e - 1.0 / 30.0).abs() < 1e-4);
    }

    #[test]
    fn frames_bucket_counts_the_time_base_in_frames() {
        let one = 1.0 / 60.0;
        assert_eq!(frames_bucket(one, one), 1);
        assert_eq!(frames_bucket(0.0, one), 1);
        assert_eq!(frames_bucket(2.0 * one, one), 2);
        assert_eq!(frames_bucket(3.0 * one, one), 3);
        assert_eq!(frames_bucket(0.2, one), 3);
        assert_eq!(frames_bucket(f32::NAN, one), 1);
    }

    #[test]
    fn hp_drop_is_a_real_lower_value() {
        assert_eq!(hp_drop(500, 420), Some(80));
        assert_eq!(hp_drop(500, 0), Some(500));
        assert_eq!(hp_drop(500, 500), None);
        assert_eq!(hp_drop(420, 500), None);
        assert_eq!(hp_drop(0, 0), None);
        assert_eq!(hp_drop(500, -1), None);
    }

    #[test]
    fn the_clock_pings_every_ten_seconds_and_quiets_down_unanswered() {
        use clock::*;
        assert!(ping_due(0, None, 0));
        assert!(!ping_due(9_999, Some(0), 1));
        assert!(ping_due(10_000, Some(0), 1));
        // A player left three pings unanswered: one ping every 5 minutes.
        assert!(!ping_due(40_000, Some(30_000), 3));
        assert!(ping_due(330_000, Some(30_000), 3));
    }

    #[test]
    fn one_silent_player_quiets_the_pings_even_when_another_answers() {
        use clock::*;
        use std::collections::{HashMap, HashSet};
        // Three players: 7 answers (a new build), 9 never does (build 21).
        let heard: HashSet<u64> = [7].into_iter().collect();
        let tries: HashMap<u64, u32> = [(7, 5), (9, 3)].into_iter().collect();
        assert_eq!(silent_tries(&[7, 9], &heard, &tries), 3);
        assert!(!ping_due(40_000, Some(30_000), silent_tries(&[7, 9], &heard, &tries)));
        // The old build leaves: every 10 s again.
        assert_eq!(silent_tries(&[7], &heard, &tries), 0);
        // A player that just joined has had no ping yet.
        assert_eq!(silent_tries(&[7, 11], &heard, &tries), 0);
        assert_eq!(silent_tries(&[], &heard, &tries), 0);
    }

    #[test]
    fn the_clock_texts_read_back_and_refuse_junk() {
        use clock::*;
        assert_eq!(parse_ping(&ping_text(77)), Some(77));
        assert_eq!(parse_ping("Tarnished"), None);
        assert_eq!(parse_pong(&pong_text(1_796_602_075_123, 77, true)), Some((1_796_602_075_123, 77, true)));
        assert_eq!(parse_pong(&pong_text(5, 6, false)), Some((5, 6, false)));
        assert_eq!(parse_pong("5 6"), None);
        assert_eq!(parse_pong("5 6 2"), None);
        assert_eq!(parse_pong("5 6 1 9"), None);
        assert_eq!(parse_pong("x 6 1"), None);
    }

    #[test]
    fn the_clock_offset_uses_the_smallest_round_trip_of_the_last_minute() {
        use clock::*;
        // The other clock reads 13.19 s ahead; a symmetric 76 ms round trip.
        assert_eq!(offset_ms(1_000_000, 1_000_000 + 13_190 + 38, 76), 13_190);
        let mut best = Best::default();
        best.add(1_000, 13_300, 300);
        best.add(11_000, 13_190, 76);
        best.add(21_000, 13_250, 180);
        assert_eq!(best.best(21_000), Some((13_190, 76, 3)));
        // A resend that came late gives a longer round trip: never chosen over the short one.
        best.add(22_000, 12_000, 2_500);
        assert_eq!(best.best(22_000).map(|b| b.0), Some(13_190));
        // A minute later the old samples are gone.
        assert_eq!(best.best(72_000), Some((13_250, 180, 2)));
        assert_eq!(best.best(200_000), None);
        // Spec 2026-12-07b/04 item 3: the same sample, with its age.
        assert_eq!(best.best_with_age(72_000), Some((13_250, 180, 51_000)));
        assert_eq!(best.best_with_age(200_000), None);
    }

    #[test]
    fn the_event_budget_keeps_four_a_second_and_six_hundred_a_session() {
        let mut b = EventBudget::new();
        let steps: Vec<EventStep> = (0..6).map(|_| b.take(1_000, EventKind::Plain)).collect();
        assert_eq!(steps.iter().filter(|s| **s == EventStep::Write).count(), 4);
        assert_eq!(b.take(2_000, EventKind::Plain), EventStep::Write);
        // Animation lines stop at 200 per fight; HP lines go on.
        let mut b = EventBudget::new();
        let mut written = 0;
        for s in 0..100u64 {
            for _ in 0..4 {
                if b.take(s * 1000, EventKind::FightAnim) == EventStep::Write {
                    written += 1;
                }
            }
        }
        assert_eq!(written, FIGHT_ANIMS_MAX);
        assert_eq!(b.take(500_000, EventKind::Plain), EventStep::Write);
        // Outside the fight the field's own 200 are untouched.
        assert_eq!(b.take(500_000, EventKind::FieldAnim), EventStep::Write);
        b.fight_started();
        assert_eq!(b.take(501_000, EventKind::FightAnim), EventStep::Write);
        // The field's animation lines stop at 200 a session; a new fight does not refill them.
        let mut b = EventBudget::new();
        let mut written = 0;
        for s in 0..100u64 {
            b.fight_started();
            for _ in 0..4 {
                if b.take(s * 1000, EventKind::FieldAnim) == EventStep::Write {
                    written += 1;
                }
            }
        }
        assert_eq!(written, FIELD_ANIMS_MAX);
        // The session's cap: one cap line, then nothing.
        let mut b = EventBudget::new();
        let mut steps = Vec::new();
        for s in 0..400u64 {
            for _ in 0..2 {
                steps.push(b.take(s * 1000, EventKind::Plain));
            }
        }
        assert_eq!(steps.iter().filter(|s| **s == EventStep::Write).count(), EVENTS_MAX as usize);
        assert_eq!(steps.iter().filter(|s| **s == EventStep::Cap).count(), 1);
        assert_eq!(steps[EVENTS_MAX as usize], EventStep::Cap);
    }

    #[test]
    fn fight_lines_have_their_own_caps() {
        // The session's cap used up outside a fight: a fight's HP and animation lines still flow.
        let mut b = EventBudget::new();
        for s in 0..301u64 {
            for _ in 0..2 {
                b.take(s * 1000, EventKind::Plain);
            }
        }
        assert_eq!(b.take(400_000, EventKind::Plain), EventStep::Quiet, "the session's cap is used up");
        b.fight_started();
        assert_eq!(b.take(401_000, EventKind::FightHp), EventStep::Write);
        assert_eq!(b.take(401_000, EventKind::FightAnim), EventStep::Write);
        // HP lines stop at FIGHT_HP_MAX per fight; a new fight starts again.
        let mut b = EventBudget::new();
        b.fight_started();
        let mut written = 0;
        for s in 0..200u64 {
            for _ in 0..4 {
                if b.take(s * 1000, EventKind::FightHp) == EventStep::Write {
                    written += 1;
                }
            }
        }
        assert_eq!(written, FIGHT_HP_MAX);
        assert_eq!(b.take(900_000, EventKind::FightHp), EventStep::Quiet);
        assert_eq!(b.take(900_000, EventKind::FightAnim), EventStep::Write, "animations have their own cap");
        b.fight_started();
        assert_eq!(b.take(901_000, EventKind::FightHp), EventStep::Write);
        // The fight's total: FIGHT_LINES_MAX lines of every fight kind together, then its cap line.
        let mut b = EventBudget::new();
        let mut steps = Vec::new();
        for s in 0..2_000u64 {
            b.fight_anims = 0;
            b.fight_hp = 0;
            steps.push(b.take(s * 1000, EventKind::FightHp));
        }
        assert_eq!(steps.iter().filter(|s| **s == EventStep::Write).count(), FIGHT_LINES_MAX as usize);
        assert_eq!(steps[FIGHT_LINES_MAX as usize], EventStep::FightCap { what: "boss fight", lines: FIGHT_LINES_MAX });
        // A fight's lines do not count toward the session's cap.
        assert_eq!(b.take(3_000_000, EventKind::Plain), EventStep::Write);
        assert_eq!(hp_kind(true), EventKind::FightHp);
        assert_eq!(hp_kind(false), EventKind::Hp);
    }

    #[test]
    fn the_session_cap_still_holds_outside_fights() {
        let mut b = EventBudget::new();
        b.fight_started();
        let mut steps = Vec::new();
        for s in 0..400u64 {
            for _ in 0..2 {
                steps.push(b.take(s * 1000, EventKind::Plain));
            }
            // Fight lines in between neither use nor stop at it.
            b.take(s * 1000, EventKind::FightAnim);
        }
        assert_eq!(steps.iter().filter(|s| **s == EventStep::Write).count(), EVENTS_MAX as usize);
        assert_eq!(steps.iter().filter(|s| **s == EventStep::Cap).count(), 1);
        b.fight_started();
        assert_eq!(b.take(900_000, EventKind::Plain), EventStep::Quiet, "a new fight never refills the session's cap");
        assert_eq!(b.take(900_000, EventKind::FieldAnim), EventStep::Quiet);
    }

    #[test]
    fn one_cap_line_per_kind_per_fight() {
        let mut b = EventBudget::new();
        let mut caps = Vec::new();
        for fight in 0..2u64 {
            b.fight_started();
            for s in 0..400u64 {
                for kind in [EventKind::FightAnim, EventKind::FightHp] {
                    if let EventStep::FightCap { what, lines } = b.take(fight * 1_000_000 + s * 1000, kind) {
                        caps.push((fight, what, lines));
                    }
                }
            }
        }
        assert_eq!(
            caps,
            vec![
                (0, "boss fight animation", FIGHT_ANIMS_MAX),
                (0, "boss fight HP", FIGHT_HP_MAX),
                (1, "boss fight animation", FIGHT_ANIMS_MAX),
                (1, "boss fight HP", FIGHT_HP_MAX),
            ]
        );
    }

    #[test]
    fn hp_lines_have_their_own_allowance() {
        // Four animation lines in a second never stop an HP line, and HP lines take nothing from them.
        let mut b = EventBudget::new();
        for _ in 0..4 {
            assert_eq!(b.take(1_000, EventKind::FieldAnim), EventStep::Write);
        }
        assert_eq!(b.take(1_000, EventKind::FieldAnim), EventStep::Quiet);
        let hp: Vec<EventStep> = (0..10).map(|_| b.take(1_000, hp_kind(false))).collect();
        assert_eq!(hp.iter().filter(|s| **s == EventStep::Write).count(), HP_PER_SECOND as usize);
        assert_eq!(b.take(2_000, EventKind::Plain), EventStep::Write);
        // After the other kinds' session cap, HP lines go on.
        let mut b = EventBudget::new();
        for s in 0..300u64 {
            for _ in 0..3 {
                b.take(s * 1000, EventKind::Plain);
            }
        }
        assert_eq!(b.take(400_000, EventKind::Plain), EventStep::Quiet);
        assert_eq!(b.take(400_000, EventKind::Hp), EventStep::Write);
        // HP_MAX caps them: one cap line, then nothing.
        let mut b = EventBudget::new();
        let mut steps = Vec::new();
        for s in 0..200u64 {
            for _ in 0..HP_PER_SECOND {
                steps.push(b.take(s * 1000, EventKind::Hp));
            }
        }
        assert_eq!(steps.iter().filter(|s| **s == EventStep::Write).count(), HP_MAX as usize);
        assert_eq!(steps.iter().filter(|s| **s == EventStep::Cap).count(), 1);
        assert_eq!(steps[HP_MAX as usize], EventStep::Cap);
    }

    #[test]
    fn an_hp_line_in_a_fight_has_its_own_allowance() {
        // In a boss fight the animation lines use their 4 a second up; the HP line (FightHp) still goes on the HP lines' own
        // second's allowance.
        let mut b = EventBudget::new();
        b.fight_started();
        for _ in 0..4 {
            assert_eq!(b.take(7_000, EventKind::FightAnim), EventStep::Write);
        }
        assert_eq!(hp_kind(true), EventKind::FightHp);
        assert_eq!(b.take(7_000, hp_kind(true)), EventStep::Write);
        assert_eq!(b.take(7_000, EventKind::FightAnim), EventStep::Quiet);
    }

    #[test]
    fn animations_outside_boss_fights_are_logged_only_near_a_hit() {
        assert_eq!(anim_kind(true, 50_000, None), Some(EventKind::FightAnim));
        assert_eq!(anim_kind(false, 50_000, None), None);
        assert_eq!(anim_kind(false, 50_000, Some(45_000)), Some(EventKind::FieldAnim));
        assert_eq!(anim_kind(false, 50_000, Some(40_000)), Some(EventKind::FieldAnim));
        assert_eq!(anim_kind(false, 50_001, Some(40_000)), None);
        assert_eq!(anim_kind(true, 50_001, Some(40_000)), Some(EventKind::FightAnim));
    }

    fn setup(speed: f64, jitter_ms: f64, frames: u8, seed: u64) -> model::Setup {
        model::Setup {
            speed,
            jitter_ms,
            send_drop: 0.01,
            loss: 0.01,
            holes: vec![(20.0, 0.067), (40.0, 0.2)],
            seconds: 60.0,
            seed,
            frames,
        }
    }

    /// On foot (6 and 10 m/s) with up to 20 ms of jitter, lost packets and the 67 / 200 ms holes: the two-frame floor
    /// gives a step spread of at most 0.3 (the live pass; build 21's model: 0.5 to 0.8), under 2 % short frames, no snap
    /// outside the holes at 6 m/s and at most one in fifty of the game's own at 10 m/s (2 a minute against about 500), and
    /// at most 25 ms more lag than the game's own time base.
    #[test]
    fn a_sixty_per_second_chase_is_smooth_with_the_floor() {
        for speed in [6.0, 10.0] {
            for jitter in [0.0, 10.0, 20.0] {
                for seed in [1, 7, 42] {
                    let off = model::run(&setup(speed, jitter, 0, seed));
                    let on = model::run(&setup(speed, jitter, 2, seed));
                    let tag = format!("{speed} m/s, {jitter} ms jitter, seed {seed}: off {off:?}, on {on:?}");
                    assert!(on.frames > 3000, "{tag}");
                    assert!(on.cv <= 0.3 && on.cv < off.cv / 2.0, "{tag}");
                    assert!(f64::from(on.short) <= f64::from(on.frames) * 0.02, "{tag}");
                    assert!(on.snaps_measured == 0 || on.snaps_measured * 50 <= off.snaps_measured, "{tag}");
                    if speed < 10.0 {
                        assert_eq!(on.snaps_measured, 0, "{tag}");
                    }
                    assert!(on.lag_ms - off.lag_ms <= 25.0 && on.lag_ms >= off.lag_ms, "{tag}");
                }
            }
        }
    }

    /// Riding (13 and 16 m/s), the model's limit of a fixed floor: two samples read in one frame right after a frame with
    /// one carry the floor's own lag plus two steps over the floor's time (1.55 x the speed with two frames, 1.38 x with
    /// three), so at 16 m/s some snaps stay: two frames take a quarter of them away or more, three frames half or more,
    /// and three frames (`smooth_partner_more`) end them at 13 m/s.
    #[test]
    fn riding_snaps_are_fewer_with_the_floor_and_end_at_thirteen_with_three_frames() {
        for seed in [1, 7, 42] {
            for jitter in [0.0, 10.0, 20.0] {
                let off = model::run(&setup(16.0, jitter, 0, seed));
                let two = model::run(&setup(16.0, jitter, 2, seed));
                let three = model::run(&setup(16.0, jitter, 3, seed));
                let tag = format!("16 m/s {jitter} ms seed {seed}: off {off:?} two {two:?} three {three:?}");
                assert!(two.snaps_measured * 4 <= off.snaps_measured * 3, "{tag}");
                assert!(three.snaps_measured * 2 <= off.snaps_measured, "{tag}");
                assert!(three.lag_ms - off.lag_ms <= 35.0, "{tag}");
                let off13 = model::run(&setup(13.0, jitter, 0, seed));
                let three13 = model::run(&setup(13.0, jitter, 3, seed));
                assert!(three13.snaps_measured <= 3 && off13.snaps_measured > 100, "13 m/s {jitter} ms seed {seed}: {off13:?} {three13:?}");
            }
        }
    }

    /// Spec 03 (docs/plans/2026-12-07/03-fast-enemy-sync.md, research 4): an enemy copy's chase (the NetAIManipulator's
    /// record apply) has the player chase's rule with a slack of 1.1 and the character's own speed cap. At 60 records a
    /// second (fast enemy sync) its own time base (one frame) makes it jerk (a spread of 0.5-0.7, a fifth of the frames
    /// short); with the two-frame floor it is smoother than at the game's own 12 a second, with no snap at 2-6 m/s under
    /// the player's 20 m/s cap and less lag.
    #[test]
    fn an_enemy_copy_at_sixty_a_second_is_smooth_with_the_floor() {
        for speed in [2.0, 4.0, 6.0] {
            for jitter in [0.0, 10.0, 20.0] {
                for seed in [1, 7, 42] {
                    let game = model::run_with(&setup(speed, jitter, 0, seed), model::Chase::enemy(SNAP_SPEED, 5));
                    let off = model::run_with(&setup(speed, jitter, 0, seed), model::Chase::enemy(SNAP_SPEED, 1));
                    let on = model::run_with(&setup(speed, jitter, 2, seed), model::Chase::enemy(SNAP_SPEED, 1));
                    let tag = format!("{speed} m/s, {jitter} ms, seed {seed}: game {game:?}, off {off:?}, on {on:?}");
                    assert!(on.frames > 3000, "{tag}");
                    assert!(off.cv > 0.45, "{tag}");
                    assert!(on.cv <= 0.3 && on.cv < off.cv / 2.0 && on.cv < game.cv, "{tag}");
                    assert!(f64::from(on.short) <= f64::from(on.frames) * 0.02, "{tag}");
                    assert_eq!(on.snaps_measured, 0, "{tag}");
                    assert!(on.lag_ms + 40.0 < game.lag_ms, "{tag}");
                }
            }
        }
    }

    /// The character's own speed cap is not charted per enemy (a param read at the manipulator's creation): with a cap
    /// near the enemy's speed both rates snap, and the floored 60 a second is still smoother than the game's own 12.
    #[test]
    fn an_enemy_copy_with_a_low_speed_cap_is_still_smoother_than_at_twelve_a_second() {
        for cap in [6.0, 8.0, 12.0] {
            for speed in [2.0, 4.0, 6.0] {
                for jitter in [0.0, 20.0] {
                    let game = model::run_with(&setup(speed, jitter, 0, 7), model::Chase::enemy(cap, 5));
                    let on = model::run_with(&setup(speed, jitter, 2, 7), model::Chase::enemy(cap, 1));
                    assert!(on.cv < game.cv, "cap {cap}, {speed} m/s, {jitter} ms: game {game:?}, on {on:?}");
                }
            }
        }
    }

    /// At the game's own rate (a record every 5th frame, 83 ms) the floor never acts: the model gives the same numbers
    /// with and without it, and the time base of 83 ms is left alone.
    #[test]
    fn the_floor_never_acts_at_twelve_a_second() {
        assert_eq!(chase_time(0.083, 1.0 / 60.0, 2), 0.083);
        assert_eq!(chase_time(0.083, 1.0 / 30.0, 2), 0.083);
        for jitter in [0.0, 10.0, 20.0] {
            for seed in [1, 7, 42] {
                let game = model::run_with(&setup(4.0, jitter, 0, seed), model::Chase::enemy(SNAP_SPEED, 5));
                let floored = model::run_with(&setup(4.0, jitter, 2, seed), model::Chase::enemy(SNAP_SPEED, 5));
                assert_eq!(format!("{game:?}"), format!("{floored:?}"), "{jitter} ms, seed {seed}");
            }
        }
    }

    #[test]
    fn the_unfloored_model_reproduces_build_21() {
        for seed in [1, 7, 42] {
            let off = model::run(&setup(6.0, 20.0, 0, seed));
            assert!(off.cv > 0.5, "{off:?}");
            assert!(off.short > off.frames / 20, "{off:?}");
            // Riding: the double steps snap.
            let riding = model::run(&setup(16.0, 20.0, 0, seed));
            assert!(riding.snaps > 50, "{riding:?}");
        }
    }

    // docs/plans/2026-12-08/03-partners-never-blink-after-a-ride.md (PORT item 145).
    use std::time::Duration;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// A frame where both the copy and this game's own player jump (the map's origin moved) is not a flip.
    #[test]
    fn an_origin_shift_that_moves_both_is_not_a_flip() {
        assert!(!flip::flip_frame(33.0, 33.0), "both moved by the shift");
        assert!(flip::flip_frame(33.0, 0.1), "only the copy jumped");
        assert!(!flip::flip_frame(9.9, 0.0), "a fast rider's step is not a flip");
        assert!(!flip::flip_frame(f32::NAN, 0.0) && !flip::flip_frame(33.0, f32::INFINITY));
        let mut w = flip::FlipWatch::default();
        for i in 0..20 {
            assert_ne!(w.note(flip::flip_frame(33.0, 33.0), ms(i * 16)), flip::FlipNote::Started);
        }
        assert!(w.episode_from.is_none());
    }

    /// Six counted frames within half a second start an episode; five do not, nor six spread over more than 0.5 s.
    #[test]
    fn six_flips_in_half_a_second_trigger() {
        let mut w = flip::FlipWatch::default();
        let notes: Vec<_> = (0..6).map(|i| w.note(true, ms(i * 33))).collect();
        assert_eq!(notes[..5], [flip::FlipNote::Counted; 5]);
        assert_eq!(notes[5], flip::FlipNote::Started);
        assert_eq!(w.episode_from, Some(ms(0)));
        assert_eq!(flip::flip_action(&w, ms(170), 0), flip::FlipAction::Correct);
        // Spread out: one every 120 ms never has six within 0.5 s.
        let mut slow = flip::FlipWatch::default();
        assert!((0..20).all(|i| slow.note(true, ms(i * 120)) != flip::FlipNote::Started));
        assert_eq!(flip::flip_action(&slow, ms(2400), 0), flip::FlipAction::None);
        // The episode ends after a quiet second and says how long it lasted.
        assert_eq!(w.note(false, ms(600)), flip::FlipNote::Quiet);
        assert_eq!(w.note(false, ms(1165)), flip::FlipNote::Ended { lasted: ms(165), corrected: false });
        assert!(w.episode_from.is_none());
    }

    /// The correction comes first, once; a re-sync only when the copy still flips two seconds after it.
    #[test]
    fn a_rebuild_only_after_a_failed_correction() {
        let mut w = flip::FlipWatch::default();
        let mut t = 0;
        while w.episode_from.is_none() {
            w.note(true, ms(t));
            t += 16;
        }
        assert_eq!(flip::flip_action(&w, ms(t), 0), flip::FlipAction::Correct);
        w.mark(flip::FlipAction::Correct, ms(t));
        let corrected = t;
        // Still flipping, but not yet two seconds on.
        while t < corrected + 1900 {
            w.note(true, ms(t));
            assert_eq!(flip::flip_action(&w, ms(t), 0), flip::FlipAction::None, "at {t}");
            t += 16;
        }
        while t < corrected + 2000 {
            w.note(true, ms(t));
            t += 16;
        }
        assert_eq!(flip::flip_action(&w, ms(t), 0), flip::FlipAction::Rebuild);
        w.mark(flip::FlipAction::Rebuild, ms(t));
        assert_eq!(flip::flip_action(&w, ms(t + 16), 0), flip::FlipAction::None, "once per episode");
        // Flip frames after the correction: when it ends, the correction did not end it.
        assert!(matches!(w.note(false, ms(t + 1100)), flip::FlipNote::Ended { corrected: false, .. }));
        // A correction that worked: nothing more.
        let mut ok = flip::FlipWatch::default();
        for i in 0..6 {
            ok.note(true, ms(i * 16));
        }
        ok.mark(flip::FlipAction::Correct, ms(100));
        assert_eq!(ok.note(false, ms(2200)), flip::FlipNote::Ended { lasted: ms(80), corrected: true }, "ended by the correction");
        assert_eq!(flip::flip_action(&ok, ms(2200), 0), flip::FlipAction::None);
    }

    fn flipping_after_correction(w: &mut flip::FlipWatch, from: u64) -> u64 {
        let mut t = from;
        for _ in 0..6 {
            w.note(true, ms(t));
            t += 16;
        }
        w.mark(flip::flip_action(w, ms(t), 0), ms(t));
        let end = t + 2100;
        while t < end {
            w.note(true, ms(t));
            t += 16;
        }
        t
    }

    /// At most one re-sync per copy in 30 s and three a session; past them the episode is given up once.
    #[test]
    fn rebuild_limits_per_copy_and_session() {
        let mut w = flip::FlipWatch::default();
        let t = flipping_after_correction(&mut w, 0);
        assert_eq!(flip::flip_action(&w, ms(t), 0), flip::FlipAction::Rebuild);
        w.mark(flip::FlipAction::Rebuild, ms(t));
        // The episode ends, a new one starts 10 s later: the copy's 30 s are not over.
        w.end();
        let t2 = flipping_after_correction(&mut w, t + 10_000);
        assert_eq!(flip::flip_action(&w, ms(t2), 1), flip::FlipAction::GiveUp);
        w.mark(flip::FlipAction::GiveUp, ms(t2));
        assert_eq!(flip::flip_action(&w, ms(t2 + 16), 1), flip::FlipAction::None, "given up once");
        // 40 s on: allowed again, unless the session's three are used.
        w.end();
        let t3 = flipping_after_correction(&mut w, t + 40_000);
        assert_eq!(flip::flip_action(&w, ms(t3), 2), flip::FlipAction::Rebuild);
        assert_eq!(flip::flip_action(&w, ms(t3), 3), flip::FlipAction::GiveUp);
    }

    /// The words count as disagreeing only after five frames, never against an unknown block.
    #[test]
    fn disagreeing_words_need_5_frames() {
        let rider = [0x3c29_2600, 0x0a00_0000, 0x3c29_2600, 0x0a00_0000];
        assert!(!flip::words_disagree(rider, 0x0a00_0000, 4));
        assert!(flip::words_disagree(rider, 0x0a00_0000, 5));
        assert!(!flip::words_disagree(rider, 0x3c29_2600, 50), "the same block");
        assert!(!flip::words_disagree(rider, u32::MAX, 50), "the horse's block unknown");
        assert!(!flip::words_disagree([u32::MAX; 4], 0x0a00_0000, 50), "a fresh copy's words");
    }

    /// The ride-end rule: a rider still linked a second after the end (or flipping its words sooner) is unlinked, never
    /// after a new mount, with a mount pending, unlinked already, or ten seconds on.
    #[test]
    fn a_rider_left_linked_after_a_ride_end_is_unlinked() {
        let v = flip::RideEndView {
            linked: true,
            riding: false,
            dismount: false,
            since_end: ms(1000),
            mounted_since: false,
            pending_mount: false,
            disagree: false,
            flipping: false,
            dismount_waits: false,
        };
        assert!(flip::ride_end_resync_due(&v));
        assert!(!flip::ride_end_resync_due(&flip::RideEndView { since_end: ms(400), ..v }), "a normal dismount ends sooner");
        assert!(flip::ride_end_resync_due(&flip::RideEndView { since_end: ms(400), disagree: true, ..v }));
        assert!(!flip::ride_end_resync_due(&flip::RideEndView { linked: false, ..v }));
        assert!(!flip::ride_end_resync_due(&flip::RideEndView { mounted_since: true, ..v }));
        assert!(!flip::ride_end_resync_due(&flip::RideEndView { pending_mount: true, ..v }));
        assert!(!flip::ride_end_resync_due(&flip::RideEndView { since_end: ms(10_001), ..v }));
        assert!([1, 3, 5, 7].iter().all(|s| flip::rider_state(*s)));
        assert!([0, 2, 4, 6, 8, -1].iter().all(|s| !flip::rider_state(*s)));
        // In the saddle of an active horse copy: never, whatever the words say.
        assert!(!flip::ride_end_resync_due(&flip::RideEndView { riding: true, disagree: true, since_end: ms(5000), ..v }));
        // A dismount start gets the dismount animation's time first.
        let d = flip::RideEndView { dismount: true, ..v };
        assert!(!flip::ride_end_resync_due(&flip::RideEndView { since_end: ms(2900), ..d }));
        assert!(flip::ride_end_resync_due(&flip::RideEndView { since_end: ms(3000), ..d }));
    }

    /// A mount (3) and its finish (5, the rider in the saddle) are never a ride end, so a partner who just mounted is
    /// never unlinked; a dismount start (6) or an end (4) opens one end, logged once.
    #[test]
    fn a_mount_then_its_finish_is_never_a_ride_end() {
        let mut r = flip::RideEnds::default();
        assert!(!r.note(flip::KIND_MOUNT, ms(0)));
        assert!(!r.note(flip::KIND_SADDLED, ms(800)));
        assert_eq!(r.open(), None, "3 then 5: riding, no end");
        // The dismount: 6 opens a dismount end (one line), a following 4 keeps it open with the end's shorter settle.
        assert!(r.note(flip::KIND_DISMOUNT, ms(10_000)));
        assert_eq!(r.open(), Some((ms(10_000), true)));
        assert!(!r.note(flip::KIND_DISMOUNT, ms(10_100)), "the same end: no second line");
        assert!(!r.note(flip::KIND_END, ms(10_400)));
        assert_eq!(r.open(), Some((ms(10_400), false)));
        assert!(!r.note(flip::KIND_END, ms(10_500)), "an end already open: no second line");
        assert_eq!(r.open(), Some((ms(10_400), false)));
        // A new mount closes it; the next end opens a new one.
        assert!(!r.note(flip::KIND_MOUNT, ms(20_000)));
        assert_eq!(r.open(), None);
        assert!(!r.note(flip::KIND_SADDLED, ms(20_800)));
        assert!(r.note(flip::KIND_END, ms(30_000)));
        assert_eq!(r.open(), Some((ms(30_000), false)));
        assert!(!r.note(9, ms(30_100)), "an unknown kind changes nothing");
        assert_eq!(r.open(), Some((ms(30_000), false)));
    }

    /// F4's receive side: a horse whose records come at the game's own pace leaves the floor; one sent every frame (a
    /// build 24 peer's fast sync) keeps it.
    #[test]
    fn a_horse_sent_every_frame_keeps_the_floor() {
        assert!(flip::remote_horse_floor_off(None), "the first record");
        assert!(flip::remote_horse_floor_off(Some(ms(67))));
        assert!(flip::remote_horse_floor_off(Some(ms(50))));
        assert!(!flip::remote_horse_floor_off(Some(ms(17))), "every frame: build 24's floor");
        assert!(!flip::remote_horse_floor_off(Some(ms(49))));
    }

    #[test]
    fn the_own_horse_goes_out_at_the_games_pace_in_forced_passes() {
        assert!(flip::own_horse_skip(true, Some(ms(17))));
        assert!(flip::own_horse_skip(true, Some(ms(66))));
        assert!(!flip::own_horse_skip(true, Some(ms(67))), "67 ms: the game's own pace");
        assert!(!flip::own_horse_skip(true, None), "never sent: it goes out");
        assert!(!flip::own_horse_skip(false, Some(ms(17))), "the game's own pass is never touched");
    }

    // docs/plans/2026-12-09/11-a-riding-partner-looks-right.md (PORT item 168).

    /// Decision 1: a dismount start whose words disagree at once (build 25: unlinked 75-84 ms in) waits for DISMOUNT_MIN,
    /// unless the flip watch sees real flipping; an end (kind 4) and the switch off keep build 25's rule.
    #[test]
    fn a_dismount_with_disagreeing_words_waits_for_its_animation() {
        let d = flip::RideEndView {
            linked: true,
            riding: false,
            dismount: true,
            since_end: ms(84),
            mounted_since: false,
            pending_mount: false,
            disagree: true,
            flipping: false,
            dismount_waits: true,
        };
        assert!(!flip::ride_end_resync_due(&d), "84 ms into the jump-off");
        assert!(!flip::ride_end_resync_due(&flip::RideEndView { since_end: ms(999), ..d }));
        assert!(flip::ride_end_resync_due(&flip::RideEndView { since_end: flip::DISMOUNT_MIN, ..d }));
        assert!(flip::ride_end_resync_due(&flip::RideEndView { flipping: true, ..d }), "a real flip still unlinks at once");
        assert!(flip::ride_end_resync_due(&flip::RideEndView { dismount_waits: false, ..d }), "switch off: build 25");
        assert!(flip::ride_end_resync_due(&flip::RideEndView { dismount: false, ..d }), "an end is not a dismount");
        assert!(!flip::ride_end_resync_due(&flip::RideEndView { disagree: false, since_end: ms(2000), ..d }), "settle 3 s");
    }

    /// Decision 3: a rider on an active horse copy gets a time base whose implied speed stays under the game's snap speed;
    /// a real jump (over 2 s at 18 m/s), a zero time base and junk stay the game's.
    #[test]
    fn a_rider_on_an_active_horse_never_snaps() {
        let frame = 1.0 / 60.0;
        for error in [0.05_f32, 0.3, 1.2, 1.5, 10.0, 36.0] {
            let t = rider_time_base(error, frame);
            assert!(t >= frame, "never shorter than the floor");
            assert!(error / t <= RIDER_SPEED + 1e-3, "error {error}: {} m/s", error / t);
            const { assert!(RIDER_SPEED + 1e-3 < SNAP_SPEED) };
            assert!(t <= SNAP_TIME);
        }
        assert_eq!(rider_time_base(0.1, 0.05), 0.05, "already slow enough: unchanged");
        assert_eq!(rider_time_base(40.0, frame), frame, "a real jump: the game's snap");
        assert_eq!(rider_time_base(1.0, 0.0), 0.0);
        assert_eq!(rider_time_base(1.0, -1.0), -1.0);
        assert_eq!(rider_time_base(f32::NAN, frame), frame);
        assert!(flip::own_horse_paced(true, false) && flip::own_horse_paced(false, true));
        assert!(!flip::own_horse_paced(true, true), "carrying with the switch on: every frame");
    }

    /// Decision 2: a kept mount waits for its horse (at most a second), is replayed once the horse is active, and is
    /// dropped when the rider or horse is gone or the rider is linked already; its finish follows at its own gap.
    #[test]
    fn a_parked_horse_mount_waits_for_the_horse() {
        use flip::MountStep::*;
        assert_eq!(flip::mount_wait_step(ms(120), true, false, false, false), Wait);
        assert_eq!(flip::mount_wait_step(ms(120), true, false, true, false), Replay);
        assert_eq!(flip::mount_wait_step(flip::MOUNT_WAIT_MAX, true, false, false, false), GiveUp);
        assert_eq!(flip::mount_wait_step(ms(10), false, false, true, false), Drop);
        assert_eq!(flip::mount_wait_step(ms(10), true, true, true, false), Drop);
        assert!(!flip::saddle_due(ms(500), ms(800)));
        assert!(flip::saddle_due(ms(800), ms(800)));
        assert!(!flip::saddle_due(ms(0), ms(0)) && flip::saddle_due(ms(1), ms(0)));
    }

    // docs/plans/2026-12-11/06-riding-partner.md (items 2 and 3).

    /// Item 3: the pair is cleared only with the switch on, for a kept mount that still waits, after the summon (the
    /// summon is made only while the pair is stored).
    #[test]
    fn a_parked_mount_clears_the_pair_only_after_its_summon() {
        assert!(flip::parked_mount_clear(true, true, true));
        assert!(!flip::parked_mount_clear(true, true, false), "before the summon: it would never be made");
        assert!(!flip::parked_mount_clear(false, true, true), "switch off: build 27");
        assert!(!flip::parked_mount_clear(true, false, true), "no kept mount waiting");
        // With the pair cleared the horse going active is a replay, not a link by the game.
        assert_eq!(flip::mount_wait_step(ms(300), true, false, true, true), flip::MountStep::Replay);
        assert_eq!(flip::mount_wait_step(ms(300), true, false, false, true), flip::MountStep::Wait);
    }

    /// Item 3: a wait that runs out with the pair cleared puts it back; without the clear it changes nothing.
    #[test]
    fn a_cleared_pair_goes_back_when_the_wait_runs_out() {
        use flip::MountStep::*;
        assert_eq!(flip::mount_wait_step(flip::MOUNT_WAIT_MAX, true, false, false, true), Restore);
        assert_eq!(flip::mount_wait_step(flip::MOUNT_WAIT_MAX + ms(500), true, false, false, true), Restore);
        assert_eq!(flip::mount_wait_step(flip::MOUNT_WAIT_MAX, true, false, false, false), GiveUp);
        assert_eq!(flip::mount_wait_step(flip::MOUNT_WAIT_MAX - ms(1), true, false, false, true), Wait);
        // An active horse at the cap is still replayed.
        assert_eq!(flip::mount_wait_step(flip::MOUNT_WAIT_MAX, true, false, true, true), Replay);
    }

    /// Item 3: a rider linked while the pair is cleared is dropped like any link, and the line says the pair was
    /// cleared; a gone rider is dropped either way.
    #[test]
    fn a_link_with_the_pair_cleared_is_dropped_and_said() {
        use flip::MountStep::*;
        assert_eq!(flip::mount_wait_step(ms(200), true, true, true, true), Drop);
        assert_eq!(flip::mount_wait_step(ms(200), true, true, false, true), Drop);
        assert_eq!(flip::mount_wait_step(ms(200), false, false, true, true), Drop);
        assert!(flip::linked_text(true).contains("pending pair cleared"));
        assert_eq!(flip::linked_text(false), "before the replay");
    }

    /// Item 2: the rider (player chase, slack 1.05) and the horse (enemy chase, slack 1.1) get time bases whose slack x
    /// time base is the same, so both close the same share of their error each frame; the rider keeps error / 18 m/s.
    #[test]
    fn rider_and_horse_get_the_same_effective_lag() {
        let dt = 1.0 / 60.0;
        let rider = ride_pair_time(0.016, dt, RIDE_PAIR_FRAMES, CHASE_SLACK, ENEMY_CHASE_SLACK, 0.5);
        let horse = ride_pair_time(0.016, dt, RIDE_PAIR_FRAMES, ENEMY_CHASE_SLACK, ENEMY_CHASE_SLACK, 0.0);
        assert!((horse - 3.0 / 60.0).abs() < 1e-6, "horse {horse}");
        assert!((rider * CHASE_SLACK - horse * ENEMY_CHASE_SLACK).abs() < 1e-6, "rider {rider} horse {horse}");
        assert!(rider > horse);
        // A larger time base already there is kept; a large error still raises the rider to error / 18.
        assert_eq!(ride_pair_time(0.5, dt, RIDE_PAIR_FRAMES, CHASE_SLACK, ENEMY_CHASE_SLACK, 1.0), 0.5);
        let big = ride_pair_time(0.016, dt, RIDE_PAIR_FRAMES, CHASE_SLACK, ENEMY_CHASE_SLACK, 9.0);
        assert!((big - 0.5).abs() < 1e-6 && 9.0 / big <= SNAP_SPEED);
        // At 30 frames a second the floor is three 30 fps frames.
        let slow = ride_pair_time(0.016, 1.0 / 30.0, RIDE_PAIR_FRAMES, ENEMY_CHASE_SLACK, ENEMY_CHASE_SLACK, 0.0);
        assert!((slow - 0.1).abs() < 1e-6);
        // Off (0 frames) and unusable slacks change nothing.
        assert_eq!(ride_pair_time(0.016, dt, 0, CHASE_SLACK, ENEMY_CHASE_SLACK, 0.5), 0.016);
        assert_eq!(ride_pair_time(0.016, dt, RIDE_PAIR_FRAMES, 0.0, ENEMY_CHASE_SLACK, 0.5), 0.016);
    }

    /// Item 2: a jump that would need more than 2 s at 18 m/s, a time base of 0 or less, over 2 s or not a number is
    /// left as it is, so the game's own snap decides.
    #[test]
    fn a_real_jump_is_still_left_to_the_game() {
        let dt = 1.0 / 60.0;
        assert_eq!(ride_pair_time(0.016, dt, RIDE_PAIR_FRAMES, CHASE_SLACK, ENEMY_CHASE_SLACK, 144.0), 0.016);
        assert_eq!(ride_pair_time(0.016, dt, RIDE_PAIR_FRAMES, CHASE_SLACK, ENEMY_CHASE_SLACK, 37.0), 0.016);
        assert!(ride_pair_time(0.016, dt, RIDE_PAIR_FRAMES, CHASE_SLACK, ENEMY_CHASE_SLACK, 35.0) > 1.9);
        assert_eq!(ride_pair_time(0.0, dt, RIDE_PAIR_FRAMES, CHASE_SLACK, ENEMY_CHASE_SLACK, 1.0), 0.0);
        assert_eq!(ride_pair_time(-1.0, dt, RIDE_PAIR_FRAMES, CHASE_SLACK, ENEMY_CHASE_SLACK, 1.0), -1.0);
        assert_eq!(ride_pair_time(2.5, dt, RIDE_PAIR_FRAMES, CHASE_SLACK, ENEMY_CHASE_SLACK, 1.0), 2.5);
        assert!(ride_pair_time(f32::NAN, dt, RIDE_PAIR_FRAMES, CHASE_SLACK, ENEMY_CHASE_SLACK, 1.0).is_nan());
    }

    /// Item 2's lines: the rider's offset on the horse along the horse's heading, the gap buckets, mean and spread.
    #[test]
    fn the_riding_pair_line_splits_the_offset_and_buckets_the_gaps() {
        let o = ride_offset([1.0, 1.2, 0.5], [0.0, 0.0, 0.0], [2.0, 0.3, 0.0]).expect("level heading");
        assert!((o[0] - 1.0).abs() < 1e-6 && (o[1] - 0.5).abs() < 1e-6 && (o[2] - 1.2).abs() < 1e-6, "{o:?}");
        let s = ride_offset([0.0, 0.0, 1.0], [0.0, 0.0, 0.0], [1.0, 0.0, 0.0]).expect("level heading");
        assert!((s[1] - 1.0).abs() < 1e-6 && s[0].abs() < 1e-6, "{s:?}");
        assert_eq!(ride_offset([1.0; 3], [0.0; 3], [0.0, 1.0, 0.0]), None, "no level heading");
        assert_eq!([0, 24, 25, 49, 50, 99, 100, 5000].map(ride_gap_bucket), [0, 0, 1, 1, 2, 2, 3, 3]);
        let mut m = MeanSpread::default();
        assert_eq!(m.get(), None);
        for v in [1.0, 3.0, f32::NAN] {
            m.add(v);
        }
        assert_eq!(m.count(), 2);
        let (mean, spread) = m.get().expect("two samples");
        assert!((mean - 2.0).abs() < 1e-6 && (spread - 1.0).abs() < 1e-6);
    }

    // docs/plans/2026-12-09b/07-riding-copies-in-place.md (PORT item 176).

    /// Decision 2: A-B-A-B at 9.66 m with spread 0 fires (build 26's 10 m watch missed it); a run, a slow walk and a
    /// spread over 0.1 m fire nothing; "ended" needs a whole second of small steps.
    #[test]
    fn an_alternating_flip_fires_and_ends_only_after_a_quiet_second() {
        let a = [10.0, 5.0, 3.0];
        let b = [19.66, 5.0, 3.0];
        let ab: Vec<[f32; 3]> = (0..7).map(|i| if i % 2 == 0 { a } else { b }).collect();
        let f = flip::alternating_flip(&ab).expect("A-B-A-B");
        assert_eq!(f.steps, 6);
        assert!((f.step_m - 9.66).abs() < 0.01 && f.spread_m < 0.01);
        let run: Vec<[f32; 3]> = (0..7).map(|i| [i as f32 * 9.66, 0.0, 0.0]).collect();
        assert_eq!(flip::alternating_flip(&run), None, "a run never comes back");
        let walk: Vec<[f32; 3]> = (0..7).map(|i| if i % 2 == 0 { [0.0; 3] } else { [1.5, 0.0, 0.0] }).collect();
        assert_eq!(flip::alternating_flip(&walk), None, "steps under 2 m");
        let spread: Vec<[f32; 3]> = (0..7).map(|i| if i % 2 == 0 { a } else { [19.66 + i as f32 * 0.05, 5.0, 3.0] }).collect();
        assert_eq!(flip::alternating_flip(&spread), None, "lengths spread over 0.1 m");
        assert_eq!(flip::alternating_flip(&ab[..6]), None, "five steps");
        assert_eq!(flip::alternating_flip(&[[f32::NAN; 3]; 7]), None);

        let mut w = flip::AltWatch::default();
        assert_eq!(w.note(false, 0.1, ms(0)), flip::AltNote::Quiet);
        assert_eq!(w.note(true, 9.66, ms(100)), flip::AltNote::Started);
        assert_eq!(w.note(false, 9.66, ms(117)), flip::AltNote::Going, "big steps go on");
        assert_eq!(w.note(false, 0.2, ms(200)), flip::AltNote::Going);
        assert_eq!(w.note(false, 3.0, ms(900)), flip::AltNote::Going, "a big step starts the quiet second again");
        assert_eq!(w.note(false, 0.2, ms(1000)), flip::AltNote::Going);
        assert_eq!(w.note(false, 0.2, ms(1999)), flip::AltNote::Going);
        assert_eq!(w.note(false, 0.2, ms(2000)), flip::AltNote::Ended { lasted: ms(1900) });
        assert_eq!(w.note(false, 0.2, ms(2100)), flip::AltNote::Quiet);
    }

    /// Decision 1: a horse 5 m or more from its rider at 0.5 s ends the ride; one settled within 0.25 s, or any distance
    /// before 0.5 s, does not.
    #[test]
    fn a_far_horse_ends_the_ride_only_after_it_had_time_to_settle() {
        assert!(flip::horse_far(5.0, ms(500)));
        assert!(flip::horse_far(150.0, ms(2000)));
        assert!(flip::horse_far(f32::NAN, ms(500)));
        assert!(!flip::horse_far(4.9, ms(500)));
        assert!(!flip::horse_far(150.0, ms(250)), "earlier checks only log");
        assert!(!flip::horse_far(1.0, ms(250)));
        use flip::OriginFrom::*;
        assert_eq!(flip::origin_from(0x3c0a_0902, 0x3c0a_0902, true, true), Same);
        assert_eq!(flip::origin_from(u32::MAX, 0x3c0a_0902, true, true), Rider);
        assert_eq!(flip::origin_from(0x3c2a_2500, 0x3c0a_0902, true, true), Rider);
        assert_eq!(flip::origin_from(u32::MAX, u32::MAX, false, true), OwnPlayer, "both unset: this game's player");
        assert_eq!(flip::origin_from(u32::MAX, 0x3c0a_0902, false, true), OwnPlayer);
        assert_eq!(flip::origin_from(u32::MAX, u32::MAX, false, false), Unknown);
    }
}
