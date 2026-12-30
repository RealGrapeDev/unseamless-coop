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

/// docs/plans/2026-12-28/10 decision 3 (`rider_no_snap`): the time base of a seated rider's own chase. The game hangs the
/// rider on its horse's saddle every frame; its own chase only pulls it off that place in between, so it is slowed down to
/// millimetres a frame (just under [`SNAP_TIME`], over which the game would jump).
pub const RIDER_REST: f32 = 1.9;

/// A seated rider copy's chase time base (pure): at least [`RIDER_REST`]; an error that would jump even so (a real
/// teleport), a time base the game's own rules decide (0 or less, over [`SNAP_TIME`]) or a non-finite value is left alone.
pub fn rider_time_base(error: f32, t: f32) -> f32 {
    if !t.is_finite() || t <= 0.0 || t > SNAP_TIME || !error.is_finite() || error < 0.0 {
        return t;
    }
    if error / RIDER_REST > SNAP_SPEED { t } else { t.max(RIDER_REST) }
}

/// docs/plans/2026-12-28/10 decision 1 (`horse_no_jump`): a ridden horse's copy closes its error at this speed at most
/// (m/s, before the chase's own slack) instead of jumping to its target.
pub const HORSE_CLOSE_SPEED: f32 = 22.0;
/// The floor of a ridden horse copy's time base, in frames.
pub const HORSE_FRAMES: u8 = 3;
/// The jump limit such a copy gets while the rule holds, and the game's own (NpcParam +0x90, the same in all five Torrent
/// rows), in m/s.
pub const HORSE_LIMIT: f32 = 40.0;
pub const HORSE_GAME_LIMIT: f32 = 16.0;
/// An error over this (metres) is a real teleport: the game jumps.
pub const HORSE_JUMP_M: f32 = 10.0;

/// A ridden horse copy's chase for one record.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HorseChase {
    pub time: f32,
    /// The jump limit is [`HORSE_LIMIT`] for this record (else the game's own).
    pub raised: bool,
}

/// The time base and limit for a record of a ridden horse (pure): `error` the distance the game will compute (`None`: a
/// record on a moving platform, or a place that could not be read: the floor only), `t` the game's time base.
pub fn horse_time_base(error: Option<f32>, t: f32, dt_ewma: f32) -> HorseChase {
    let floored = chase_time(t, dt_ewma, HORSE_FRAMES);
    let Some(error) = error else { return HorseChase { time: floored, raised: false } };
    if !t.is_finite() || t <= 0.0 || t > SNAP_TIME || !error.is_finite() || error > HORSE_JUMP_M {
        return HorseChase { time: t, raised: false };
    }
    HorseChase { time: floored.max(error / HORSE_CLOSE_SPEED), raised: true }
}

/// The game's own pace of a 0x04 record (seconds): every 5th frame at 60.
pub const ENEMY_PACE: f32 = 0.083;

/// An enemy copy's time base (pure; docs/plans/2026-12-28/10 decision 2): the floor of `frames` frames ([`chase_time`]; 0 =
/// off, nothing changes), and, for an error the game would have chased at its own pace ([`ENEMY_PACE`] x `limit`, the
/// copy's own jump limit), at least error / limit: records sent more often than the game sends them must not shrink the
/// distance at which it jumps.
pub fn enemy_time_base(error: Option<f32>, t: f32, dt_ewma: f32, limit: f32, frames: u8) -> f32 {
    let floored = chase_time(t, dt_ewma, frames);
    if frames == 0 || !t.is_finite() || t <= 0.0 || floored >= ENEMY_PACE || !limit.is_finite() || limit <= 0.0 {
        return floored;
    }
    match error {
        // A hair over error / limit: the game's test is "over the limit".
        Some(e) if e.is_finite() && e <= limit * ENEMY_PACE => floored.max(e / limit * 1.001),
        _ => floored,
    }
}

/// docs/plans/2026-12-28/10 decision 4 (`horse_anchor`): a 0x04 record is a place minus the sender's ChrIns +0x80, and the
/// receiver adds its own copy's +0x80, which collects the map's origin shifts from the moment the copy is made. A copy made
/// mid-world misses the earlier ones, so a ridden pair stands a fixed vector off its real place. The rider's own samples are
/// exact (block id and place in the block), which gives that vector D: rider target - (rider - horse) - horse target.
pub mod anchor {
    use std::time::Duration;

    /// D over this (metres) in [`FRAMES`] looks in a row, which agree within [`SPREAD_M`], is a wrong origin.
    pub const FAR_M: f32 = 3.0;
    pub const FRAMES: usize = 3;
    pub const SPREAD_M: f32 = 0.5;
    /// D over this is not believed.
    pub const MAX_M: f32 = 2000.0;
    /// The origin moves in steps of this: every +0x80 the logs show is a multiple of it in all three axes (29 logs, 2654
    /// values, 67 different ones). So a wrong origin is off by such a point exactly, a D within [`GRID_NEAR_M`] of one is that
    /// point (the rest is the pair's own movement between two messages), and any other D has another cause.
    pub const GRID_M: f32 = 8.0;
    pub const GRID_NEAR_M: f32 = 1.0;
    /// After the correction the next look waits this long (the next records and the game's one jump).
    pub const SETTLE: Duration = Duration::from_millis(250);

    pub fn length(v: [f32; 3]) -> f32 {
        (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
    }

    fn minus(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
        [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
    }

    /// Whether the last looks at D (oldest first) say that the pair stands apart from its messages (pure): the newest, when
    /// [`FRAMES`] of them are over [`FAR_M`], not over [`MAX_M`], finite, and the same vector within [`SPREAD_M`].
    fn apart(history: &[[f32; 3]]) -> Option<[f32; 3]> {
        let last = history.get(history.len().checked_sub(FRAMES)?..)?;
        let newest = *last.last()?;
        let good = |d: &[f32; 3]| {
            let m = length(*d);
            m.is_finite() && m > FAR_M && m <= MAX_M && length(minus(*d, newest)) <= SPREAD_M
        };
        last.iter().all(good).then_some(newest)
    }

    /// What is added to the copy's origin after the last looks at D (oldest first; pure): the point of the origin's own grid
    /// that they agree on, or `None`.
    pub fn anchor_step(history: &[[f32; 3]]) -> Option<[f32; 3]> {
        let newest = apart(history)?;
        let grid = newest.map(|v| (v / GRID_M).round() * GRID_M);
        (length(minus(newest, grid)) <= GRID_NEAR_M).then_some(grid)
    }

    /// What one look did.
    #[derive(Debug, Clone, Copy, PartialEq)]
    pub enum AnchorNote {
        Quiet,
        /// Add this to the copy's origin (`from`: the length of D before).
        Add { by: [f32; 3], from: f32 },
        /// The correction as it turned out, once: the length of D before and after.
        Settled { from: f32, to: f32 },
        /// A D that is no wrong origin (off the grid, over [`MAX_M`] or not finite), once a ride: nothing is changed.
        NotOurs(f32),
    }

    /// One ride's anchor: at most one correction.
    #[derive(Debug, Clone, Default)]
    pub struct HorseAnchor {
        history: Vec<[f32; 3]>,
        corrected: Option<(Duration, f32)>,
        settled: bool,
        said: bool,
    }

    impl HorseAnchor {
        /// One look, on a frame in which both targets are fresh, at `now` on any monotonic clock.
        pub fn note(&mut self, d: [f32; 3], now: Duration) -> AnchorNote {
            let m = length(d);
            if let Some((at, from)) = self.corrected {
                if self.settled || now.saturating_sub(at) < SETTLE {
                    return AnchorNote::Quiet;
                }
                self.settled = true;
                return AnchorNote::Settled { from, to: m };
            }
            if self.history.len() == FRAMES {
                self.history.remove(0);
            }
            self.history.push(d);
            if let Some(by) = anchor_step(&self.history) {
                self.corrected = Some((now, m));
                return AnchorNote::Add { by, from: m };
            }
            let odd = !m.is_finite() || m > MAX_M || apart(&self.history).is_some();
            if odd && !std::mem::replace(&mut self.said, true) { AnchorNote::NotOurs(m) } else { AnchorNote::Quiet }
        }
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
    use super::{
        CHASE_SLACK, ENEMY_CHASE_SLACK, HORSE_GAME_LIMIT, HORSE_LIMIT, SNAP_SPEED, SNAP_TIME, chase_time, enemy_time_base, horse_time_base,
    };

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
        /// The longest displayed step after the warm-up over the sender's own step (holes included).
        pub max_step: f64,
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
        pub rule: Rule,
    }

    /// Which of this mod's time base rules the receiving chase has.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Rule {
        /// [`chase_time`] with the setup's frames (0: the game's own).
        Floor,
        /// [`enemy_time_base`] with the setup's frames.
        Enemy,
        /// [`horse_time_base`]: a ridden horse.
        Horse,
    }

    impl Chase {
        /// The other player's chase at our `fast_sync` (build 22's model).
        pub const PLAYER: Chase = Chase { slack: CHASE_SLACK, snap_speed: SNAP_SPEED, send_every: 1, rule: Rule::Floor };

        /// An enemy copy's chase with the speed cap `snap_speed`, the sender every `send_every` frames.
        pub fn enemy(snap_speed: f32, send_every: u32) -> Chase {
            Chase { slack: ENEMY_CHASE_SLACK, snap_speed, send_every, rule: Rule::Floor }
        }

        /// The same with the jump distance of the game's own pace kept (docs/plans/2026-12-28/10 decision 2).
        pub fn enemy_kept(snap_speed: f32, send_every: u32) -> Chase {
            Chase { rule: Rule::Enemy, ..Chase::enemy(snap_speed, send_every) }
        }

        /// A ridden horse's copy (docs/plans/2026-12-28/10 decision 1), sent every frame.
        pub const RIDDEN_HORSE: Chase = Chase { slack: ENEMY_CHASE_SLACK, snap_speed: HORSE_GAME_LIMIT, send_every: 1, rule: Rule::Horse };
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
                let err = x - pos;
                let error = Some(err.abs() as f32);
                let (t, limit) = match chase.rule {
                    Rule::Floor => (chase_time(time, FRAME as f32, s.frames), chase.snap_speed),
                    Rule::Enemy => (enemy_time_base(error, time, FRAME as f32, chase.snap_speed, s.frames), chase.snap_speed),
                    Rule::Horse => {
                        let h = horse_time_base(error, time, FRAME as f32);
                        (h.time, if h.raised { HORSE_LIMIT } else { chase.snap_speed })
                    }
                };
                if err.abs() < 0.001 {
                    vel = 0.0;
                } else if t <= 0.0 || t > SNAP_TIME || err.abs() / f64::from(t) > f64::from(limit) {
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
            if f >= WARMUP {
                out.max_step = out.max_step.max((pos - before).abs() / (s.speed * FRAME));
            }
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

    // ---- docs/plans/2026-12-28/09-a-partners-mount-plays-the-mount.md (`mount_real_branch`, PORT item 194) ----
    //
    // The ride receive plays a mount (kind 3) only with both copies active; with the horse copy parked it stores a "was
    // already riding" pair, which the game consumes in the very frame the horse becomes active: both straight in the saddle.
    // So a mount read then is kept, the pair is cleared before the horse can wake, the horse is woken, and the mount is run.

    /// A kept mount waits this long at most for its horse; then the pair goes back (the rider is seated by the game later).
    pub const MOUNT_WAIT_MAX: Duration = Duration::from_secs(1);
    /// A finish (kind 5) for a rider on foot at most this long before a kind 3 means "already riding".
    pub const ALREADY_RIDING: Duration = Duration::from_secs(1);
    /// A copy left in the jump-on (raw 3) this long without a finish or an end is seated by the game's own finish request.
    pub const JUMP_ON_MAX: Duration = Duration::from_secs(3);
    /// The raw ride node states the plans name: the jump-on and the saddle, for the rider and its horse.
    pub const RIDER_MOUNTING: i32 = 3;
    pub const RIDER_SEATED: i32 = 5;
    pub const HORSE_MOUNTING: i32 = 4;
    pub const HORSE_SEATED: i32 = 6;

    /// What this game sees of a kept mount's two copies this frame.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct MountView {
        /// The rider is in this frame's player set and its horse is still the same object, in the same load.
        pub present: bool,
        /// The rider's raw ride node state (-1: none, the copy is not active).
        pub rider_raw: i32,
        /// Both copies are active and the horse is out of its parking state.
        pub ready: bool,
    }

    /// What is known of a kept mount.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct MountKept {
        pub since: Duration,
        /// The partner rode already ([`already_riding`]): the pair stays, the game seats both.
        pub already_riding: bool,
        /// [`MountPlan::Prepare`] was done.
        pub prepared: bool,
        /// An end or a dismount (kind 4 or 6) of this ride was read meanwhile.
        pub ended: bool,
    }

    /// The next step for a kept mount (pure).
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum MountPlan {
        /// First, before the horse can wake: the pending pair is cleared (left for a partner who rode already).
        Prepare,
        /// The horse is being woken: wait.
        Wait,
        /// Both copies are active: the kept mount runs through the game's own receive.
        Run,
        /// The game seated a partner who rode already.
        Seated,
        /// [`MOUNT_WAIT_MAX`] is over: the pending pair goes back.
        PairBack,
        /// Forget it: the copies are gone, the rider is linked already, or the ride is over.
        Drop,
    }

    pub fn mount_plan(v: &MountView, k: &MountKept) -> MountPlan {
        if !v.present {
            return MountPlan::Drop;
        }
        if rider_state(v.rider_raw) {
            return if k.already_riding { MountPlan::Seated } else { MountPlan::Drop };
        }
        if !k.prepared {
            return MountPlan::Prepare;
        }
        if v.ready && !k.already_riding {
            return MountPlan::Run;
        }
        if k.since < MOUNT_WAIT_MAX {
            MountPlan::Wait
        } else if k.already_riding || k.ended {
            MountPlan::Drop
        } else {
            MountPlan::PairBack
        }
    }

    /// The next step for the messages of a ride read while its mount waited (pure).
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum KeptStep {
        /// Not yet.
        Wait,
        /// Run a message of this kind; the kept one is used up when it is its own kind.
        Run(u8),
        /// The kept one has nothing left to do.
        Skip,
        /// Nothing kept, or the ride is over.
        Done,
    }

    /// The oldest kept message (its kind, and how long after the mount it was read), `since_run` after the mount ran, with
    /// the rider's raw node: each comes as long after the run as it came after the mount, one a frame, and a dismount only
    /// from the saddle (the game drops it anywhere else).
    pub fn kept_step(head: Option<(u8, Duration)>, since_run: Duration, rider_raw: i32) -> KeptStep {
        let Some((kind, gap)) = head else { return KeptStep::Done };
        if !rider_state(rider_raw) || since_run > gap + JUMP_ON_MAX {
            return KeptStep::Done;
        }
        if since_run < gap.max(Duration::from_millis(1)) {
            return KeptStep::Wait;
        }
        match (kind, rider_raw) {
            (KIND_END, _) => KeptStep::Run(KIND_END),
            (KIND_SADDLED | KIND_DISMOUNT, 1) => KeptStep::Wait,
            (KIND_SADDLED | KIND_DISMOUNT, RIDER_MOUNTING) => KeptStep::Run(KIND_SADDLED),
            (KIND_DISMOUNT, RIDER_SEATED) => KeptStep::Run(KIND_DISMOUNT),
            _ => KeptStep::Skip,
        }
    }

    /// Whether a kind 3 is for a partner who rode already (pure): a kind 5 for this rider, on foot here (`node`), came at
    /// most [`ALREADY_RIDING`] before it.
    pub fn already_riding(kind5_age: Option<Duration>, node: i32) -> bool {
        kind5_age.is_some_and(|a| a <= ALREADY_RIDING) && !rider_state(node)
    }

    /// Whether a kind 3 is a mount this game has already (pure): its rider sits on that very horse here. The game's receive
    /// would play the jump-on again (it skips only a rider who is still jumping on).
    pub fn mount_known(rider_raw: i32, same_horse: bool) -> bool {
        rider_raw == RIDER_SEATED && same_horse
    }

    /// What this game sends again of its own ride for a game that just loaded.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Resend {
        /// Jumping on: the mount.
        Mount,
        /// In the saddle: finish, mount, finish. The first says "already riding", the last seats a copy whose horse was
        /// awake and played the mount.
        Riding,
    }

    pub fn resend_due(rider: i32, horse: i32) -> Option<Resend> {
        match (rider, horse) {
            (RIDER_MOUNTING, HORSE_MOUNTING) => Some(Resend::Mount),
            (RIDER_SEATED, HORSE_SEATED) => Some(Resend::Riding),
            _ => None,
        }
    }

    /// Whether a copy hangs in the jump-on (pure): `mounting_for` in raw 3, `ended` = an end or dismount was read since.
    pub fn jump_on_stuck(mounting_for: Duration, ended: bool) -> bool {
        mounting_for >= JUMP_ON_MAX && !ended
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

    /// docs/plans/2026-12-09/11 decision 3 (`rider_no_snap`, send side): while this game's own horse carries its player, the horse
    /// goes out in every forced pass (every frame), so the other game's horse copy (and the rider linked to it) keeps
    /// the receive side's floor; on foot, or with the switch off, F4's pacing ([`own_horse_skip`]) stays.
    pub fn own_horse_paced(rider_no_snap: bool, carrying: bool) -> bool {
        !(rider_no_snap && carrying)
    }

    /// F4 (receive side): another player's horse records come at the game's own pace when the previous one was applied
    /// at least this long ago (a build 25 sender paces its horse at [`OWN_HORSE_EVERY`]; a build 24 sender still sends it
    /// every frame).
    pub const HORSE_PACED: Duration = Duration::from_millis(50);

    /// Whether another player's horse copy that nobody rides is left off the enemy floor for this apply (a ridden one has its
    /// own rule, [`super::horse_time_base`]): only when its records arrive at the game's own pace (the previous apply [`HORSE_PACED`] or more ago, or none yet); a horse sent every frame (a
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

    // docs/plans/2026-12-28/10-the-ridden-horse-moves-without-jumps.md (PORT item 195).

    /// Decision 3: a seated rider's own chase hardly moves it between two hangings on the saddle; a real jump, a time base the
    /// game's own rules decide and junk stay the game's.
    #[test]
    fn a_seated_riders_own_chase_rests() {
        let frame = 1.0 / 60.0;
        for error in [0.0_f32, 0.05, 1.3, 10.0, 37.0] {
            let t = rider_time_base(error, frame);
            assert_eq!(t, RIDER_REST);
            assert!(error / t <= SNAP_SPEED && t <= SNAP_TIME, "error {error}: no jump");
        }
        // The usual 1.3 m between rider and target: about a centimetre a frame, and the saddle takes it back.
        assert!(1.3 / (CHASE_SLACK * RIDER_REST) * frame < 0.012);
        assert_eq!(rider_time_base(40.0, frame), frame, "a real jump: the game's snap");
        assert_eq!(rider_time_base(1.0, 0.0), 0.0);
        assert_eq!(rider_time_base(1.0, -1.0), -1.0);
        assert_eq!(rider_time_base(1.0, 2.5), 2.5);
        assert_eq!(rider_time_base(f32::NAN, frame), frame);
        assert!(flip::own_horse_paced(true, false) && flip::own_horse_paced(false, true));
        assert!(!flip::own_horse_paced(true, true), "carrying with the switch on: every frame");
    }

    fn gallop(speed: f64, jitter_ms: f64, seed: u64, holes: Vec<(f64, f64)>) -> model::Setup {
        model::Setup { holes, ..setup(speed, jitter_ms, 2, seed) }
    }

    /// Decision 1: at a gallop with one or two records late every second (and the odd one lost) the copy never jumps and
    /// moves evenly, where build 27's rule jumps; a 200 ms hole is closed without a jump too.
    #[test]
    fn a_gallop_with_one_or_two_late_records_never_jumps() {
        for speed in [11.0, 12.5, 14.0] {
            for seed in [1, 7, 42] {
                let late: Vec<(f64, f64)> = (2..58).map(|s| (f64::from(s), if s % 2 == 0 { 0.017 } else { 0.034 })).collect();
                let old = model::run_with(&gallop(speed, 10.0, seed, late.clone()), model::Chase::enemy(HORSE_GAME_LIMIT, 1));
                let new = model::run_with(&gallop(speed, 10.0, seed, late), model::Chase::RIDDEN_HORSE);
                let tag = format!("{speed} m/s, seed {seed}: build 27 {old:?}, now {new:?}");
                assert_eq!(new.snaps, 0, "{tag}");
                assert!(old.snaps > 20, "{tag}");
                assert!(new.cv < 0.25 && new.max_step < 2.0, "{tag}");
                let hole = model::run_with(&gallop(speed, 10.0, seed, vec![(20.0, 0.2)]), model::Chase::RIDDEN_HORSE);
                assert_eq!(hole.snaps, 0, "{hole:?}");
            }
        }
        // The implied speed is always under the raised limit.
        for error in [0.0_f32, 0.6, 3.0, 9.9] {
            let h = horse_time_base(Some(error), 1.0 / 60.0, 1.0 / 60.0);
            assert!(h.raised && error / h.time <= HORSE_CLOSE_SPEED + 1e-3 && h.time <= SNAP_TIME, "{error}: {h:?}");
            const { assert!(HORSE_CLOSE_SPEED < HORSE_LIMIT) };
        }
    }

    #[test]
    fn a_real_teleport_still_jumps() {
        let frame = 1.0 / 60.0;
        for (error, t) in [(10.1, frame), (150.0, frame), (3.0, 2.5), (3.0, 0.0), (f32::NAN, frame)] {
            let h = horse_time_base(Some(error), t, frame);
            assert!(!h.raised && h.time == t, "{error} m, {t} s: left to the game: {h:?}");
        }
        assert!(10.1 / frame > HORSE_GAME_LIMIT, "and the game jumps");
    }

    /// Decision 2: at 60 records a second an error the game would chase at its own pace is chased, one over it still jumps, and
    /// the copy jumps no more often than the game's own copies do.
    #[test]
    fn our_floor_never_shrinks_the_games_jump_distance() {
        let frame = 1.0 / 60.0;
        for limit in [6.0_f32, 16.0, 30.0] {
            for part in [0.05, 0.45, 0.9, 1.0] {
                let error = limit * ENEMY_PACE * part;
                let t = enemy_time_base(Some(error), frame, frame, limit, 2);
                assert!(error / t <= limit, "limit {limit}, error {error}: {t}");
                assert!((2.0 * frame - 1e-6..=ENEMY_PACE * 1.002).contains(&t));
            }
            let far = limit * ENEMY_PACE * 1.05;
            assert_eq!(enemy_time_base(Some(far), frame, frame, limit, 2), chase_time(frame, frame, 2), "the game would jump too");
        }
        // Off, at the game's own pace, without a place or a limit: as before.
        assert_eq!(enemy_time_base(Some(1.0), frame, frame, 16.0, 0), frame);
        assert_eq!(enemy_time_base(Some(1.3), 0.083, frame, 16.0, 2), 0.083);
        assert_eq!(enemy_time_base(None, frame, frame, 16.0, 2), chase_time(frame, frame, 2));
        assert_eq!(enemy_time_base(Some(1.0), frame, frame, 0.0, 2), chase_time(frame, frame, 2));
        assert_eq!(enemy_time_base(Some(1.0), 0.0, frame, 16.0, 2), 0.0);
        for (speed, limit) in [(6.0, 8.0), (10.0, 16.0)] {
            let old = model::run_with(&setup(speed, 20.0, 2, 7), model::Chase::enemy(limit, 1));
            let kept = model::run_with(&setup(speed, 20.0, 2, 7), model::Chase::enemy_kept(limit, 1));
            assert!(kept.snaps_measured == 0 && old.snaps_measured > 20, "{speed} m/s, limit {limit}: {old:?} {kept:?}");
        }
    }

    #[test]
    fn a_platform_record_gets_the_plain_floor() {
        let frame = 1.0 / 60.0;
        assert_eq!(horse_time_base(None, frame, frame), HorseChase { time: chase_time(frame, frame, HORSE_FRAMES), raised: false });
        assert_eq!(horse_time_base(None, 0.083, frame).time, 0.083);
    }

    /// Decision 4: the evening's first ride: 146-165 m off. Three looks that agree correct it, exactly (the origin moves in
    /// steps of 8 m), once; nothing is written after it.
    #[test]
    fn the_anchor_corrects_a_mid_world_copy_once() {
        use anchor::{AnchorNote, HorseAnchor, length};
        let wrong = [168.0_f32, -120.0, -400.0];
        let seen = |i: u32| [wrong[0] + 0.2 * (i % 2) as f32, wrong[1], wrong[2] - 0.15];
        let mut a = HorseAnchor::default();
        assert_eq!(a.note(seen(0), ms(0)), AnchorNote::Quiet);
        assert_eq!(a.note(seen(1), ms(17)), AnchorNote::Quiet);
        let AnchorNote::Add { by, from } = a.note(seen(2), ms(33)) else { panic!("three looks") };
        assert_eq!(by, wrong);
        assert!((from - length(wrong)).abs() < 1.0);
        assert_eq!(a.note(seen(3), ms(50)), AnchorNote::Quiet, "the next records have not come yet");
        assert_eq!(a.note([0.2, 0.0, -0.1], ms(300)), AnchorNote::Settled { from, to: length([0.2, 0.0, -0.1]) });
        for i in 0..500 {
            assert_eq!(a.note(if i > 400 { wrong } else { [0.25, 0.0, 0.0] }, ms(400 + i * 16)), AnchorNote::Quiet);
        }
    }

    /// A vector that is no point of the origin's grid has another cause (a rider whose block is not loaded here keeps its last
    /// place): nothing is changed, one line says so.
    #[test]
    fn a_distance_off_the_grid_is_not_an_origin() {
        use anchor::{AnchorNote, HorseAnchor};
        assert_eq!(anchor::anchor_step(&[[100.0, 3.0, 0.0]; 3]), None);
        assert_eq!(anchor::anchor_step(&[[8.0, 0.0, 0.0]; 3]), Some([8.0, 0.0, 0.0]));
        assert_eq!(anchor::anchor_step(&[[8.0, 0.0, 0.0]; 2]), None, "two looks");
        let mut a = HorseAnchor::default();
        let notes: Vec<AnchorNote> = (0..50).map(|i| a.note([100.0, 3.0, 0.0], ms(i * 16))).filter(|n| *n != AnchorNote::Quiet).collect();
        assert!(matches!(notes[..], [AnchorNote::NotOurs(_)]), "{notes:?}");
        let mut a = HorseAnchor::default();
        assert_eq!(a.note([5000.0, 0.0, 0.0], ms(0)), AnchorNote::NotOurs(5000.0));
        assert_eq!(a.note([f32::NAN, 0.0, 0.0], ms(17)), AnchorNote::Quiet);
    }

    #[test]
    fn an_ordinary_ride_is_not_corrected() {
        use anchor::{AnchorNote, HorseAnchor};
        let mut a = HorseAnchor::default();
        // Up to a few frames of movement between the two messages, any direction, and one teleport's odd look.
        for i in 0..2000u64 {
            let v = 0.7 * ((i % 7) as f32 / 7.0 - 0.5);
            let d = if i == 900 { [40.0, 0.0, 8.0] } else { [v, 0.1, -v] };
            assert_eq!(a.note(d, ms(i * 16)), AnchorNote::Quiet);
        }
        // A growing distance (records of one of the two missing) is no fixed vector.
        let growing: Vec<[f32; 3]> = (0..3).map(|i| [7.0 + 0.6 * i as f32, 0.0, 0.0]).collect();
        assert_eq!(anchor::anchor_step(&growing), None);
    }

    /// docs/plans/2026-12-28/09-a-partners-mount-plays-the-mount.md (PORT item 194).
    mod mounts {
        use super::flip::{self, KeptStep, MountKept, MountPlan, MountView, Resend};
        use super::ms;
        use std::time::Duration;

        const WAITING: MountView = MountView { present: true, rider_raw: 0, ready: false };
        const KEPT: MountKept = MountKept { since: Duration::ZERO, already_riding: false, prepared: false, ended: false };

        /// The pair is what seats the rider in the very frame the horse wakes: it goes first, whatever else is true.
        #[test]
        fn the_pair_is_cleared_before_the_horse_wakes() {
            assert_eq!(flip::mount_plan(&WAITING, &KEPT), MountPlan::Prepare);
            assert_eq!(flip::mount_plan(&MountView { ready: true, ..WAITING }, &KEPT), MountPlan::Prepare, "awake in the same frame");
            assert_eq!(flip::mount_plan(&WAITING, &MountKept { since: ms(3000), ..KEPT }), MountPlan::Prepare);
        }

        #[test]
        fn the_kept_mount_runs_once_and_in_order() {
            let k = MountKept { since: ms(17), prepared: true, ..KEPT };
            assert_eq!(flip::mount_plan(&WAITING, &k), MountPlan::Wait);
            let awake = MountView { ready: true, ..WAITING };
            assert_eq!(flip::mount_plan(&awake, &k), MountPlan::Run);
            assert_eq!(flip::mount_plan(&MountView { rider_raw: 3, ..awake }, &k), MountPlan::Drop, "linked: never a second time");
            assert_eq!(flip::mount_plan(&MountView { present: false, ..awake }, &k), MountPlan::Drop);
            // The finish comes as long after the run as it came after the mount.
            let finish = Some((flip::KIND_SADDLED, ms(870)));
            assert_eq!(flip::kept_step(finish, ms(500), 3), KeptStep::Wait);
            assert_eq!(flip::kept_step(finish, ms(870), 3), KeptStep::Run(flip::KIND_SADDLED));
            assert_eq!(flip::kept_step(finish, ms(870), 5), KeptStep::Skip, "seated already");
            // A dismount only from the saddle: the game would drop it in the jump-on.
            let off = Some((flip::KIND_DISMOUNT, ms(900)));
            assert_eq!(flip::kept_step(off, ms(899), 5), KeptStep::Wait);
            assert_eq!(flip::kept_step(off, ms(900), 3), KeptStep::Run(flip::KIND_SADDLED), "the finish first");
            assert_eq!(flip::kept_step(off, ms(917), 5), KeptStep::Run(flip::KIND_DISMOUNT));
            assert_eq!(flip::kept_step(Some((flip::KIND_END, ms(0))), ms(0), 3), KeptStep::Wait, "never in the run's own frame");
            assert_eq!(flip::kept_step(Some((flip::KIND_END, ms(0))), ms(17), 3), KeptStep::Run(flip::KIND_END));
            assert_eq!(flip::kept_step(off, ms(917), 0), KeptStep::Done, "the ride is over");
            assert_eq!(flip::kept_step(off, ms(3901), 3), KeptStep::Done, "a finish that never took");
            assert_eq!(flip::kept_step(None, ms(17), 3), KeptStep::Done);
        }

        #[test]
        fn a_sleeping_horse_gives_the_pair_back_after_a_second() {
            let k = MountKept { since: ms(999), prepared: true, ..KEPT };
            assert_eq!(flip::mount_plan(&WAITING, &k), MountPlan::Wait);
            let late = MountKept { since: flip::MOUNT_WAIT_MAX, ..k };
            assert_eq!(flip::mount_plan(&WAITING, &late), MountPlan::PairBack);
            assert_eq!(flip::mount_plan(&WAITING, &MountKept { ended: true, ..late }), MountPlan::Drop, "off the horse again: no pair");
            // Awake in the last moment: the mount.
            assert_eq!(flip::mount_plan(&MountView { ready: true, ..WAITING }, &late), MountPlan::Run);
        }

        #[test]
        fn a_kind_5_before_a_kind_3_is_already_riding() {
            assert!(flip::already_riding(Some(ms(0)), 0));
            assert!(flip::already_riding(Some(ms(1000)), -1), "a copy not active yet");
            assert!(!flip::already_riding(Some(ms(1001)), 0));
            assert!(!flip::already_riding(None, 0), "an ordinary mount");
            assert!(!flip::already_riding(Some(ms(10)), 3), "the finish of the mount before");
            // The pair stays and the game seats both: no jump-on that never was.
            let k = MountKept { since: ms(50), already_riding: true, prepared: true, ended: false };
            let awake = MountView { ready: true, ..WAITING };
            assert_eq!(flip::mount_plan(&awake, &k), MountPlan::Wait);
            assert_eq!(flip::mount_plan(&MountView { rider_raw: 5, ..awake }, &k), MountPlan::Seated);
            assert_eq!(flip::mount_plan(&WAITING, &MountKept { since: ms(1000), ..k }), MountPlan::Drop, "the pair is still there");
        }

        #[test]
        fn resend_in_the_saddle_too() {
            assert_eq!(flip::resend_due(3, 4), Some(Resend::Mount));
            assert_eq!(flip::resend_due(5, 6), Some(Resend::Riding));
            for (r, h) in [(0, 0), (1, 2), (7, 8), (5, 4), (3, 6), (5, -1)] {
                assert_eq!(flip::resend_due(r, h), None, "{r}/{h}");
            }
            // A game that sees the ride already does not play the jump-on again.
            assert!(flip::mount_known(5, true));
            assert!(!flip::mount_known(5, false) && !flip::mount_known(0, true) && !flip::mount_known(7, true));
        }

        #[test]
        fn a_stuck_jump_on_is_finished() {
            assert!(!flip::jump_on_stuck(ms(870), false));
            assert!(!flip::jump_on_stuck(ms(2999), false));
            assert!(flip::jump_on_stuck(flip::JUMP_ON_MAX, false));
            assert!(!flip::jump_on_stuck(ms(5000), true), "its end was read: the ride-end rule has it");
        }
    }
}
