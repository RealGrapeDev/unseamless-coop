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
}
