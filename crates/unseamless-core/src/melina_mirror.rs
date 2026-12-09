//! Melina at a grace on both screens (docs/plans/2026-12-07c/07-melina-on-both-screens.md, PORT item 132): the pure
//! decisions. The cdylib's talk_sync (talk commands 128 / 129, the talk script update) and melina_mirror (placement,
//! teardown) drive them.
//!
//! Static analysis of 2.7.2.0 (read-only, PORT item 132): Melina at a grace is a local character the grace talk's
//! controller (`CSTalkDynamicChrCtrl`, the talk instance's +0xA8) creates after talk command 128; only the resting
//! player's game has her. The game that spawns her tells the others (SHOW: the eight 128 arguments, the talk script's
//! key, a sequence; the same SHOW every [`HEARTBEAT`]; HIDE when she goes). A receiver arms its own grace controller of
//! the same talk script with the game's own command 128 (only when idle); she is listen-only there, and only the
//! talking player's game ends her.

use std::time::{Duration, Instant};

/// Melina's NpcParam id (the only character mirrored; command 128's second argument).
pub const MELINA_NPC_PARAM: u32 = 21_800_000;
/// Her own talk script's key (talk ESD id, map block): she is not a map character.
pub const MELINA_TALK_ESD: i32 = 3000;
pub const MELINA_TALK_BLOCK: u32 = 0xFFFF_FFFF;
/// The sender repeats its SHOW this often while she stands.
pub const HEARTBEAT: Duration = Duration::from_secs(5);
/// A receiver hides her after this long without a SHOW.
pub const STALE: Duration = Duration::from_secs(12);
/// A receiver's armed controller that has not created her by then is unarmed.
pub const CREATE_WITHIN: Duration = Duration::from_secs(2);
/// A pending SHOW no talk script with its key picked up in this time is logged as not shown (once per sequence).
pub const UNSEEN_AFTER: Duration = Duration::from_secs(2);
/// The teardown removes her only when her talk script updated this recently in this load.
pub const TEARDOWN_FRESH: Duration = Duration::from_millis(500);
/// The sender waits this long after its 128 for the controller's character before it stops waiting for one.
pub const SENDER_CREATE_WITHIN: Duration = Duration::from_secs(3);

/// Whether this game's world is ready for an arm.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ready {
    Ready,
    SwitchOff,
    Loading,
    Cutscene,
    /// A world reset (an instant join's or leave's rest) is due or running.
    WorldReset,
}

/// What a receiver does with a SHOW for the talk script that is updating now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arm {
    /// Call this game's own command 128 on the controller.
    Arm,
    /// Not shown, and why (the log line's words).
    NotShown(&'static str),
}

/// A receiver's arm (pure): ready, the controller idle (state None, no character, no spawn asked), no Melina of this
/// game's own, and not already armed for this sequence.
pub fn arm(ready: Ready, controller_idle: bool, own_melina: bool, seq_seen: bool) -> Arm {
    if seq_seen {
        return Arm::NotShown("already armed for this sequence");
    }
    match ready {
        Ready::Ready => {}
        Ready::SwitchOff => return Arm::NotShown("switch off"),
        Ready::Loading => return Arm::NotShown("loading"),
        Ready::Cutscene => return Arm::NotShown("cutscene"),
        Ready::WorldReset => return Arm::NotShown("waiting for the world reset"),
    }
    if own_melina {
        return Arm::NotShown("own Melina");
    }
    if !controller_idle {
        return Arm::NotShown("controller busy");
    }
    Arm::Arm
}

/// A controller is idle for an arm (pure): state None (0), no character, no spawn asked.
pub fn controller_idle(state: u32, spawned: usize, spawn_asked: u8) -> bool {
    state == 0 && spawned == 0 && spawn_asked == 0
}

/// What this game's own command 128 means for a mirror on the same controller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handover {
    /// The mirror is dropped: she is this game's own now (a later HIDE is ignored).
    HandedOver,
    /// No mirror: an ordinary own spawn.
    Own,
}

/// This game's own 128 (pure).
pub fn on_own_128(mirrored: bool) -> Handover {
    if mirrored { Handover::HandedOver } else { Handover::Own }
}

/// What this game's own command 128 does to the mirror (pure; review fix). The game stores a 128 only in state None,
/// but the handover (decision 5) holds in any state: a mirrored Melina stands in state 2 or 3 when this game's own grace
/// talk asks for her (its sit, "Talk to Melina", her Roundtable invitation), and that own talk must not stay
/// listen-only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Own128 {
    /// Not this game's grace controller, or a 128 the game ignores (not None) on a controller that is not mirrored.
    Ignore,
    /// An ordinary own spawn (state None, no mirror): the sender's SHOW.
    Show,
    /// The mirror is dropped and she is this game's own (then the sender's SHOW: she stands, or this 128 spawns her).
    HandOver,
}

pub fn own_128(is_script_ctrl: bool, state: u32, mirrored: bool) -> Own128 {
    if !is_script_ctrl {
        Own128::Ignore
    } else if on_own_128(mirrored) == Handover::HandedOver {
        Own128::HandOver
    } else if state == 0 {
        Own128::Show
    } else {
        Own128::Ignore
    }
}

/// This game's own 129 (its sit or stand) is skipped only for the mirrored controller (owner decision 2). The mod's own
/// hide call is never skipped (its caller tests that).
pub fn skip_own_129(mirrored: bool) -> bool {
    mirrored
}

/// The receiver hides her (pure): a HIDE came, the sender left or the session ended, or [`STALE`] without a SHOW.
pub fn hide_due(last_beat: Instant, now: Instant, hide_seen: bool, sender_gone: bool) -> bool {
    hide_seen || sender_gone || now.saturating_duration_since(last_beat) >= STALE
}

/// A HIDE ends a mirror only when it is for that mirror's sender and sequence (pure): a HIDE for one never shown here is
/// a no-op.
pub fn hide_matches(mirror: Option<(u64, u32)>, hide: (u64, u32)) -> bool {
    mirror == Some(hide)
}

/// The host passes a guest's SHOW / HIDE on to the other guests once (pure).
pub fn relay(host: bool, from_guest: bool, already: bool) -> bool {
    host && from_guest && !already
}

/// Only Melina is mirrored (pure).
pub fn mirrored_npc(npc_param: u32) -> bool {
    npc_param == MELINA_NPC_PARAM
}

/// Whether a talk script's line is reported to the others (pure): never her own script's while she is a mirror here
/// (listen-only; the sender reports her lines).
pub fn report_line(esd: i32, block: u32, mirrored: bool) -> bool {
    !(mirrored && esd == MELINA_TALK_ESD && block == MELINA_TALK_BLOCK)
}

/// A talk start (env 56) on a talk instance is refused here (pure): her instance while she is a mirror.
pub fn refuse_talk_start(mirror_ti: Option<usize>, ti: usize) -> bool {
    ti >= 0x10000 && mirror_ti == Some(ti)
}

/// The armed controller's progress (pure).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Create {
    Wait,
    Created,
    /// Not created within [`CREATE_WITHIN`]: unarm.
    Unarm,
}

pub fn create_check(armed_for: Duration, created: bool) -> Create {
    if created {
        Create::Created
    } else if armed_for >= CREATE_WITHIN {
        Create::Unarm
    } else {
        Create::Wait
    }
}

/// What a teardown (TEARDOWN, an in-place switch) does with the mirror.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Teardown {
    /// No mirror: nothing.
    Nothing,
    /// The game's own Remove step on the controller.
    Remove,
    /// Her talk script did not update in the last [`TEARDOWN_FRESH`] of this load: not touched.
    Stale,
}

/// What the teardown's Remove does on a fresh controller (pure; review fix): the Remove step deletes only a created
/// character and never clears the spawn request (+0xB0), so an armed but not yet created mirror has its request taken
/// back instead (else the controller would create her later, from the sender's arguments, unmirrored).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoveStep {
    /// Her character exists: the game's own Remove step.
    Remove,
    /// No character, a spawn asked in state None: the request byte back to 0.
    TakeBack,
    /// Neither: nothing to do.
    Nothing,
}

pub fn remove_step(state: u32, spawned: bool, spawn_asked: bool) -> RemoveStep {
    if spawned {
        RemoveStep::Remove
    } else if state == 0 && spawn_asked {
        RemoveStep::TakeBack
    } else {
        RemoveStep::Nothing
    }
}

/// A hidden mirror whose dismiss has not finished in this long is let go (pure; review fix): her controller steps only
/// inside its talk script's distance gate, so a receiver who walked out of range would keep the mirror (and every new
/// SHOW waiting behind it) until the next load. The game finishes the stored dismiss when this player comes back.
pub const HIDE_WAIT: Duration = Duration::from_secs(5);

pub fn hide_waited_out(asked_for: Duration, seconds: f32) -> bool {
    let anim = if seconds.is_finite() { seconds.clamp(0.0, 60.0) } else { 0.0 };
    asked_for >= HIDE_WAIT.max(Duration::from_secs_f32(anim) + Duration::from_secs(2))
}

/// Why a pending SHOW is not shown after [`UNSEEN_AFTER`] (pure): `mirror` is `Some(hiding)` when another mirror
/// stands here (one mirror at a time).
pub fn unseen_reason(mirror: Option<bool>) -> &'static str {
    match mirror {
        None => "no such talk script updating here",
        Some(true) => "an earlier mirror is still being hidden",
        Some(false) => "another player's Melina is mirrored here",
    }
}

pub fn teardown(mirrored: bool, same_load: bool, since_update: Duration) -> Teardown {
    if !mirrored {
        Teardown::Nothing
    } else if same_load && since_update <= TEARDOWN_FRESH {
        Teardown::Remove
    } else {
        Teardown::Stale
    }
}

/// The sender's controller after its 128 (pure): whether a heartbeat is due now.
pub fn heartbeat_due(created: bool, last_sent: Instant, now: Instant) -> bool {
    created && now.saturating_duration_since(last_sent) >= HEARTBEAT
}

/// The sender reads her live spot again on every talk script update this long before a heartbeat is due (spec
/// 2026-12-08/08 decision 5, review fix): the heartbeat goes from the frame tick, which runs before the talk scripts'
/// update in a frame, so the newest read is at most a frame old when the beat goes.
pub const LIVE_LEAD: Duration = Duration::from_millis(500);
/// A live read older than this is not sent (the creation spot goes instead).
pub const LIVE_FRESH: Duration = Duration::from_secs(1);

/// Whether the sender reads her live spot on this script update (pure).
pub fn live_read_due(created: bool, last_sent: Instant, now: Instant) -> bool {
    heartbeat_due(created, last_sent, now + LIVE_LEAD)
}

/// Whether a live read this old goes with the heartbeat (pure).
pub fn live_fresh(age: Duration) -> bool {
    age <= LIVE_FRESH
}

/// A SHOW: who has her, where, and the game's own command 128 arguments (raw, in order: model, NpcParam, think, talk
/// ESD, appear animation, flag, two floats as their bits).
#[derive(Clone, Debug, PartialEq)]
pub struct Show {
    pub name: String,
    /// The sending game's own token (random per run): a receiver ignores its own SHOW relayed back.
    pub origin: u64,
    /// The sending player's Steam id (on the wire only, never logged): the character she stands beside.
    pub steam: u64,
    pub seq: u32,
    pub esd: i32,
    pub block: u32,
    pub args: [u32; 8],
    /// The sending player's Havok position: captured with [`Show::spot`] when there is one (spec 2026-12-08/08), else
    /// at its command 128.
    pub pos: [f32; 3],
    /// Where the sender's game placed her (spec 2026-12-08/08): one appended field, ignored by build 24's decoder; None
    /// from a build 24 sender or when the placement did not run.
    pub spot: Option<Spot>,
}

impl Show {
    /// The `who` text of the progress message (`|` separated; the name first, as every progress message). Always at
    /// most [`MAX_PROGRESS_NAME`](crate::protocol::MAX_PROGRESS_NAME) bytes: the name is shortened, never the spot.
    pub fn encode(&self) -> String {
        let args: Vec<String> = self.args.iter().map(|a| format!("{a:x}")).collect();
        let spot = self.spot.map(|s| format!("|{}", s.encode())).unwrap_or_default();
        let rest = format!(
            "|{:x}|{:x}|{}|{}|{:x}|{}|{},{},{}{spot}",
            self.origin,
            self.steam,
            self.seq,
            self.esd,
            self.block,
            args.join(","),
            metres(self.pos[0]),
            metres(self.pos[1]),
            metres(self.pos[2])
        );
        let name = self.name.replace('|', " ");
        let name = cut(&name, crate::protocol::MAX_PROGRESS_NAME.saturating_sub(rest.len()));
        format!("{name}{rest}")
    }

    pub fn decode(who: &str) -> Option<Show> {
        let mut p = who.split('|');
        let name = p.next()?.to_string();
        let origin = u64::from_str_radix(p.next()?, 16).ok()?;
        let steam = u64::from_str_radix(p.next()?, 16).ok()?;
        let seq = p.next()?.parse().ok()?;
        let esd = p.next()?.parse().ok()?;
        let block = u32::from_str_radix(p.next()?, 16).ok()?;
        let args: Vec<u32> = p.next()?.split(',').map(|a| u32::from_str_radix(a, 16).ok()).collect::<Option<Vec<u32>>>()?;
        let args = <[u32; 8]>::try_from(args).ok()?;
        let pos: Vec<f32> = p.next()?.split(',').map(|v| v.parse::<f32>().ok()).collect::<Option<Vec<f32>>>()?;
        let pos = <[f32; 3]>::try_from(pos).ok()?;
        // Build 24 sends no spot; an unreadable one counts as none (the game's own pick there).
        let spot = p.next().and_then(Spot::decode);
        Some(Show { name, origin, steam, seq, esd, block, args, pos, spot })
    }
}

/// `s` cut to at most `max` bytes on a character boundary.
fn cut(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// A position in metres on the wire: two decimals, held within +-100 km (a junk read never widens the text).
fn metres(v: f32) -> String {
    let v = if v.is_finite() { v.clamp(-100_000.0, 100_000.0) } else { 0.0 };
    format!("{v:.2}")
}

/// Centimetres on the wire (+-100 km).
fn cm(v: f32) -> i32 {
    if v.is_finite() { (v * 100.0).round().clamp(-10_000_000.0, 10_000_000.0) as i32 } else { 0 }
}

/// An angle in (-pi, pi].
pub fn wrap_pi(a: f32) -> f32 {
    if !a.is_finite() {
        return 0.0;
    }
    let tau = std::f32::consts::TAU;
    let mut a = a % tau;
    if a > std::f32::consts::PI {
        a -= tau;
    } else if a <= -std::f32::consts::PI {
        a += tau;
    }
    a
}

/// The difference of two yaws in degrees, -180..180.
pub fn yaw_diff_deg(a: f32, b: f32) -> f32 {
    wrap_pi(a - b).to_degrees()
}

// ---- where she stands (docs/plans/2026-12-08/08-melina-where-she-stands.md, PORT item 150) ----------------------------
//
// The placement `0x140E9F740` reads the main player itself and STORES her spot and (0, yaw, 0, 0) into its two output
// locals; build 24's write before it was discarded (her spot beside the watching player, facing it). The sender records
// what its game placed (after the original); the receiver overwrites its own game's pick after its original. Research
// R-a: the game's block-local transform is the position minus the block's origin (a pure translation). Its per-frame
// `block_position` refresh feeds it the mount's position while riding and a stored height in a special-height state, so
// a player's place (`Own`) is its own Havok position put through that same transform in one call (never
// `block_position` beside the rider's Havok position): local and Havok are then one translation apart, and block-local
// places bridge two games' Havok frames.

/// Where the sender's game placed her: the sender's block (`current_block_id`, level 00), her position local to it,
/// her Havok position on the sender's game and her yaw.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub block: u32,
    pub local: [f32; 3],
    pub havok: [f32; 3],
    pub yaw: f32,
}

/// A player's place read in one frame: its block (level 00), its block-local position (`block_position`) and its Havok
/// position.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Own {
    pub block: u32,
    pub local: [f32; 3],
    pub havok: [f32; 3],
}

fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// The distance between two points.
pub fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    let d = sub(a, b);
    (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
}

fn finite(v: [f32; 3]) -> bool {
    v.iter().all(|c| c.is_finite())
}

impl Spot {
    /// The sender's record of its game's placement: her Havok spot and yaw, and this player's place in the same call
    /// (local = B + (H - P)).
    pub fn placed(her: [f32; 3], yaw: f32, sender: Own) -> Spot {
        Spot { block: sender.block, local: add(sender.local, sub(her, sender.havok)), havok: her, yaw: wrap_pi(yaw) }
    }

    /// `blk,lx,ly,lz,hx,hy,hz,yaw`: the block in hex, positions in cm, the yaw in mrad.
    pub fn encode(&self) -> String {
        format!(
            "{:x},{},{},{},{},{},{},{}",
            self.block,
            cm(self.local[0]),
            cm(self.local[1]),
            cm(self.local[2]),
            cm(self.havok[0]),
            cm(self.havok[1]),
            cm(self.havok[2]),
            (wrap_pi(self.yaw) * 1000.0).round() as i32
        )
    }

    pub fn decode(text: &str) -> Option<Spot> {
        let mut p = text.split(',');
        let block = u32::from_str_radix(p.next()?, 16).ok()?;
        let mut v = [0f32; 7];
        for slot in v.iter_mut() {
            *slot = p.next()?.trim().parse::<i32>().ok()? as f32;
        }
        if p.next().is_some() {
            return None;
        }
        let m = |c: f32| c / 100.0;
        Some(Spot {
            block,
            local: [m(v[0]), m(v[1]), m(v[2])],
            havok: [m(v[3]), m(v[4]), m(v[5])],
            yaw: v[6] / 1000.0,
        })
    }
}

/// A place in metres a distance can be taken in: the open world's tiles (areas 60 and 61; block bytes area, x, z,
/// level; tile size 256 m << level) share one grid, every other map only itself. (Moved from follow_host.)
pub fn grid(block: u32, pos: [f32; 3]) -> (u32, [f32; 3]) {
    let area = block >> 24;
    let level = block & 0xff;
    if (area == 60 || area == 61) && level <= 2 {
        let size = 256.0 * (1u32 << level) as f32;
        let (x, z) = (((block >> 16) & 0xff) as f32, ((block >> 8) & 0xff) as f32);
        return ((area << 8) | level, [x * size + pos[0], pos[1], z * size + pos[2]]);
    }
    (block, pos)
}

/// How far apart two places are (`None`: different maps, not comparable). (Moved from follow_host.)
pub fn apart(a: (u32, [f32; 3]), b: (u32, [f32; 3])) -> Option<f32> {
    let (ga, pa) = grid(a.0, a.1);
    let (gb, pb) = grid(b.0, b.1);
    (ga == gb).then(|| dist(pa, pb))
}

/// Two blocks the block bridge crosses: the same block, or open-world tiles (areas 60 / 61) of one area and level at
/// most one tile apart.
pub fn bridgeable(a: u32, b: u32) -> bool {
    if a == b {
        return true;
    }
    let (area_a, area_b) = (a >> 24, b >> 24);
    let open = |area: u32| area == 60 || area == 61;
    if !open(area_a) || area_a != area_b || (a & 0xff) != (b & 0xff) || (a & 0xff) > 2 {
        return false;
    }
    let dx = ((a >> 16) & 0xff).abs_diff((b >> 16) & 0xff);
    let dz = ((a >> 8) & 0xff).abs_diff((b >> 8) & 0xff);
    dx <= 1 && dz <= 1
}

/// The block bridge: her spot in this game's Havok frame = own P + (grid(her block, L) - grid(own block, own B)).
pub fn bridge(own: Own, spot: Spot) -> Option<[f32; 3]> {
    if !bridgeable(spot.block, own.block) {
        return None;
    }
    let (gs, ps) = grid(spot.block, spot.local);
    let (go, po) = grid(own.block, own.local);
    let here = add(own.havok, sub(ps, po));
    (gs == go && finite(here)).then_some(here)
}

/// The drawn sender: her spot = the sender as drawn here + (her Havok spot - the sender's Havok position there).
pub fn drawn(spot: Spot, sender_pos: [f32; 3], drawn_sender: [f32; 3]) -> Option<[f32; 3]> {
    let here = add(drawn_sender, sub(spot.havok, sender_pos));
    finite(here).then_some(here)
}

/// Where the placement's outputs came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Via {
    /// The block bridge (the same map).
    Block,
    /// The sender as this game draws it.
    Drawn,
    /// The game's own pick (beside this player, facing it): no spot, or neither bridge.
    Own,
}

impl Via {
    pub fn word(self) -> &'static str {
        match self {
            Via::Block => "block",
            Via::Drawn => "drawn",
            Via::Own => "own",
        }
    }
}

/// The receiver's placement outputs after the game's own (pure): the block bridge first, the drawn sender second, the
/// game's pick last. The position keeps the game's w; the orientation gets the sender's yaw in y and keeps x, z and w.
/// She is placed exactly even on the watching player's spot (owner decision 10: the game's push separates them).
pub fn place_here(
    own: Option<Own>,
    spot: Option<Spot>,
    show_pos: [f32; 3],
    drawn_sender: Option<[f32; 3]>,
    game_pos: [f32; 4],
    game_rot: [f32; 4],
) -> ([f32; 4], [f32; 4], Via) {
    let Some(spot) = spot.filter(|s| s.yaw.is_finite()) else { return (game_pos, game_rot, Via::Own) };
    let (at, via) = if let Some(at) = own.and_then(|o| bridge(o, spot)) {
        (at, Via::Block)
    } else if let Some(at) = drawn_sender.and_then(|d| drawn(spot, show_pos, d)) {
        (at, Via::Drawn)
    } else {
        return (game_pos, game_rot, Via::Own);
    };
    ([at[0], at[1], at[2], game_pos[3]], [game_rot[0], spot.yaw, game_rot[2], game_rot[3]], via)
}

/// The sender waits this long after its 128 for the placement's spot before it sends its first SHOW without one.
pub const SPOT_WAIT: Duration = Duration::from_secs(1);

/// The sender's first SHOW (pure).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FirstShow {
    /// Not yet: the placement has not run.
    Wait,
    /// With the spot its game's placement recorded.
    Placed,
    /// With her live spot (she already stood: a handover, or the placement was missed).
    Live,
    /// Without a spot (the switch off, or [`SPOT_WAIT`] passed with nothing).
    NoSpot,
}

pub fn first_show(want_spot: bool, placed: bool, live: bool, waited: Duration) -> FirstShow {
    if !want_spot {
        FirstShow::NoSpot
    } else if placed {
        FirstShow::Placed
    } else if live {
        FirstShow::Live
    } else if waited >= SPOT_WAIT {
        FirstShow::NoSpot
    } else {
        FirstShow::Wait
    }
}

/// At most this many "her spot here vs the sender's live spot" lines per mirror.
pub const DRIFT_LINES: u32 = 10;
/// The first drift line waits this long after she was created.
pub const DRIFT_FIRST: Duration = Duration::from_secs(2);

/// Whether a drift line is due (pure): the first [`DRIFT_FIRST`] after her creation, then one per heartbeat that
/// carried a spot, at most [`DRIFT_LINES`].
pub fn drift_due(created_for: Option<Duration>, first_logged: bool, beat_waiting: bool, lines: u32) -> bool {
    let Some(created_for) = created_for else { return false };
    lines < DRIFT_LINES && ((!first_logged && created_for >= DRIFT_FIRST) || (first_logged && beat_waiting))
}

/// What a receiver does when its armed controller did not create her within [`CREATE_WITHIN`] (pure; decision 4): with
/// `melina_rearm` the SHOW goes back to pending with that script marked tried (the next script with the same key is
/// armed, and a heartbeat clears the tried list for a re-arm); without, build 24 (the sequence is done).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unarmed {
    Pending,
    Done,
}

pub fn unarmed(rearm: bool) -> Unarmed {
    if rearm { Unarmed::Pending } else { Unarmed::Done }
}

/// A talk script may be armed for a pending SHOW (pure): not one already tried for it.
pub fn arm_candidate(tried: &[usize], ti: usize) -> bool {
    !tried.contains(&ti)
}

// ---- on time and moving (docs/plans/2026-12-09/10-melina-mirror-on-time-and-moving.md, PORT item 167) -----------------
//
// Build 25: a SHOW's arm used up the right grace script's 2 s while the watcher was 26 m away (the controller steps only
// for a player in its talk range), so she came 22 s late. With `melina_rearm_in_range` a script is tried only while this
// player is within its talk range of her spot, and in range a script whose controller never took the request (still in
// state None) is left after [`TRY_FRAMES`] frames. Her gestures: the probe lines only (switch 221 reserved).

/// The talk range a script uses when its own (+0x84) is negative: WorldTalkMan's default (PORT item 132 research 2).
pub const TALK_RANGE_DEFAULT: f32 = 17.0;
/// In range, an armed script whose controller is still in state None after this many frames is left for the next one
/// (8 graces in under 2 s).
pub const TRY_FRAMES: u32 = 10;
/// Her animation changes are logged at most once in this time (a few a second).
pub const ANIM_GAP: Duration = Duration::from_millis(250);

/// A script's talk range from its +0x84 field (pure).
pub fn talk_range(field: f32) -> f32 {
    if field.is_finite() && field >= 0.0 { field } else { TALK_RANGE_DEFAULT }
}

/// Whether a script may be armed (or its try counted) now (pure): this player within `range` of her spot; an unknown
/// distance counts as in range (build 25).
pub fn may_try(dist: Option<f32>, range: f32) -> bool {
    match dist {
        Some(d) if d.is_finite() => d <= range,
        _ => true,
    }
}

/// Frames an armed script gets in range to take the spawn request (pure).
pub fn try_budget_frames() -> u32 {
    TRY_FRAMES
}

/// The armed script's progress with `melina_rearm_in_range` (pure): created -> Created; this player out of range ->
/// Wait (nothing counts, nothing moves on); in range, a controller still in state None after [`TRY_FRAMES`] frames ->
/// Unarm (the request not taken: the wrong grace); one that took it -> [`create_check`] on the time armed in range.
pub fn try_check(created: bool, in_range: bool, frames_in_range: u32, state: u32, armed_for: Duration) -> Create {
    if created {
        Create::Created
    } else if !in_range {
        Create::Wait
    } else if state == 0 {
        if frames_in_range >= try_budget_frames() { Create::Unarm } else { Create::Wait }
    } else {
        create_check(armed_for, false)
    }
}

/// Whether her animation `anim` is logged now (pure): a new id (not -1, unread), at most one each [`ANIM_GAP`]; a change
/// held back is logged once the gap is over (its id still differs from the last logged).
pub fn anim_due(last: Option<(i32, Instant)>, anim: i32, now: Instant) -> bool {
    if anim < 0 {
        return false;
    }
    match last {
        None => true,
        Some((id, at)) => id != anim && now.saturating_duration_since(at) >= ANIM_GAP,
    }
}

/// Her facing toward `target` (pure): her yaw, the bearing to the target (`atan2(dx, dz)`; the game's yaw convention is
/// not charted, so both are logged raw) and their difference, in degrees; `None` with the target on her spot.
pub fn facing(her: [f32; 3], yaw: f32, target: [f32; 3]) -> Option<(f32, f32, f32)> {
    let (dx, dz) = (target[0] - her[0], target[2] - her[2]);
    let d2 = dx * dx + dz * dz;
    if d2.is_nan() || d2 < 1e-4 {
        return None;
    }
    let bearing = dx.atan2(dz);
    Some((wrap_pi(yaw).to_degrees(), bearing.to_degrees(), yaw_diff_deg(yaw, bearing)))
}

/// The dismiss the grace talk itself issues (every command 129 in build 23's logs: animation 20010, 1.4 s): a receiver
/// hides her with it when the sender's own arguments are not known (a stale heartbeat, the sender gone).
pub const DISMISS_ANIM: i32 = 20010;
pub const DISMISS_SECONDS: f32 = 1.4;

/// A HIDE: who, the sender's token and sequence, the sender's own 129 arguments, and why.
#[derive(Clone, Debug, PartialEq)]
pub struct Hide {
    pub name: String,
    pub origin: u64,
    pub seq: u32,
    pub anim: i32,
    pub seconds: f32,
    pub why: String,
}

impl Hide {
    pub fn encode(&self) -> String {
        format!(
            "{}|{:x}|{}|{}|{}|{}",
            self.name.replace('|', " "),
            self.origin,
            self.seq,
            self.anim,
            self.seconds,
            self.why.replace('|', " ")
        )
    }

    pub fn decode(who: &str) -> Option<Hide> {
        let mut p = who.splitn(6, '|');
        let name = p.next()?.to_string();
        let origin = u64::from_str_radix(p.next()?, 16).ok()?;
        let seq = p.next()?.parse().ok()?;
        let anim = p.next()?.parse().ok()?;
        let seconds = p.next()?.parse().ok()?;
        let why = p.next().unwrap_or("").to_string();
        Some(Hide { name, origin, seq, anim, seconds, why })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Spec 2026-12-09/10 decision 1: out of range the try is kept (no unarm, nothing counts); an unknown distance
    /// counts as in range; a negative range field is the default 17 m.
    #[test]
    fn out_of_range_keeps_the_try() {
        assert_eq!(talk_range(-1.0), TALK_RANGE_DEFAULT);
        assert_eq!(talk_range(f32::NAN), TALK_RANGE_DEFAULT);
        assert_eq!(talk_range(12.0), 12.0);
        assert!(!may_try(Some(26.4), talk_range(-1.0)), "build 25: the host 26.4 m away");
        assert!(may_try(Some(1.5), talk_range(-1.0)));
        assert!(may_try(None, 17.0));
        assert_eq!(try_check(false, false, 50, 0, Duration::from_secs(30)), Create::Wait);
        assert_eq!(try_check(true, false, 0, 3, Duration::ZERO), Create::Created);
    }

    /// Same decision: in range, a controller that never took the request is left after 10 frames; one that took it gets
    /// build 25's 2 s.
    #[test]
    fn ten_frames_per_candidate() {
        assert_eq!(try_budget_frames(), 10);
        assert_eq!(try_check(false, true, 9, 0, Duration::from_millis(150)), Create::Wait);
        assert_eq!(try_check(false, true, 10, 0, Duration::from_millis(160)), Create::Unarm);
        assert_eq!(try_check(false, true, 40, 1, Duration::from_millis(700)), Create::Wait, "taken: creating");
        assert_eq!(try_check(false, true, 120, 1, CREATE_WITHIN), Create::Unarm);
        // 8 graces of a block tried in under 2 s at 60 fps.
        assert!(8 * try_budget_frames() < 120);
    }

    /// Same spec, decision 2's probe: a change of her animation is logged at most once each 250 ms, a held-back change
    /// once the gap is over; an unread animation never.
    #[test]
    fn animation_changes_are_rate_limited() {
        let t = Instant::now();
        assert!(anim_due(None, 0, t));
        assert!(!anim_due(None, -1, t));
        assert!(!anim_due(Some((90000, t)), 90000, t + Duration::from_secs(5)), "no change");
        assert!(!anim_due(Some((90000, t)), 90010, t + Duration::from_millis(100)));
        assert!(anim_due(Some((90000, t)), 90010, t + ANIM_GAP));
    }

    /// Same spec, decision 3: the facing line's angles.
    #[test]
    fn facing_names_the_bearing_and_the_difference() {
        let (yaw, bearing, off) = facing([0.0; 3], 0.0, [0.0, 0.0, 5.0]).unwrap();
        assert!(yaw.abs() < 1e-3 && bearing.abs() < 1e-3 && off.abs() < 1e-3);
        let (_, bearing, off) = facing([0.0; 3], 0.0, [5.0, 1.0, 0.0]).unwrap();
        assert!((bearing - 90.0).abs() < 1e-3 && (off + 90.0).abs() < 1e-3);
        assert_eq!(facing([1.0, 0.0, 1.0], 0.0, [1.0, 3.0, 1.0]), None);
    }

    #[test]
    fn armed_only_when_ready_and_idle() {
        assert_eq!(arm(Ready::Ready, true, false, false), Arm::Arm);
        assert_eq!(arm(Ready::Ready, false, false, false), Arm::NotShown("controller busy"));
        assert_eq!(arm(Ready::Loading, true, false, false), Arm::NotShown("loading"));
        assert_eq!(arm(Ready::Cutscene, true, false, false), Arm::NotShown("cutscene"));
        assert_eq!(arm(Ready::WorldReset, true, false, false), Arm::NotShown("waiting for the world reset"));
        assert_eq!(arm(Ready::SwitchOff, true, false, false), Arm::NotShown("switch off"));
        assert!(controller_idle(0, 0, 0));
        assert!(!controller_idle(2, 0, 0));
        assert!(!controller_idle(0, 0x1234_0000, 0));
        assert!(!controller_idle(0, 0, 1));
    }

    #[test]
    fn own_melina_wins_and_handover() {
        assert_eq!(arm(Ready::Ready, true, true, false), Arm::NotShown("own Melina"));
        assert_eq!(on_own_128(true), Handover::HandedOver);
        assert_eq!(on_own_128(false), Handover::Own);
    }

    /// Review fix: the handover holds in any state (a mirrored Melina stands in state 2 or 3 when this game's own grace
    /// talk asks for her); without a mirror only a 128 in state None is a spawn; another script's controller is ignored.
    #[test]
    fn own_128_hands_over_in_any_state() {
        for state in 0..=4 {
            assert_eq!(own_128(true, state, true), Own128::HandOver);
            assert_eq!(own_128(false, state, true), Own128::Ignore);
        }
        assert_eq!(own_128(true, 0, false), Own128::Show);
        assert_eq!(own_128(true, 2, false), Own128::Ignore);
        assert_eq!(own_128(true, 3, false), Own128::Ignore);
        assert_eq!(own_128(false, 0, false), Own128::Ignore);
    }

    /// Review fix: the teardown deletes a created mirror, takes back an armed one's spawn request, else nothing.
    #[test]
    fn teardown_takes_back_an_armed_spawn() {
        assert_eq!(remove_step(3, true, false), RemoveStep::Remove);
        assert_eq!(remove_step(2, true, false), RemoveStep::Remove);
        assert_eq!(remove_step(0, false, true), RemoveStep::TakeBack);
        assert_eq!(remove_step(0, false, false), RemoveStep::Nothing);
        assert_eq!(remove_step(4, false, true), RemoveStep::Nothing);
    }

    /// Review fix: a hide left waiting out of range is let go after [`HIDE_WAIT`] (longer for a long dismiss), and a
    /// SHOW waiting behind another mirror says so.
    #[test]
    fn a_hide_out_of_range_is_let_go() {
        assert!(!hide_waited_out(Duration::from_secs(4), DISMISS_SECONDS));
        assert!(hide_waited_out(HIDE_WAIT, DISMISS_SECONDS));
        assert!(!hide_waited_out(Duration::from_secs(9), 8.0));
        assert!(hide_waited_out(Duration::from_secs(10), 8.0));
        assert!(hide_waited_out(HIDE_WAIT, f32::NAN));
        assert!(!hide_waited_out(Duration::from_secs(61), 1000.0));
        assert!(hide_waited_out(Duration::from_secs(62), 1000.0));
        assert_eq!(unseen_reason(None), "no such talk script updating here");
        assert_eq!(unseen_reason(Some(true)), "an earlier mirror is still being hidden");
        assert_eq!(unseen_reason(Some(false)), "another player's Melina is mirrored here");
    }

    #[test]
    fn one_arm_per_sequence() {
        assert_eq!(arm(Ready::Ready, true, false, true), Arm::NotShown("already armed for this sequence"));
    }

    #[test]
    fn hide_for_one_never_shown_is_a_noop() {
        assert!(!hide_matches(None, (7, 1)));
        assert!(!hide_matches(Some((7, 2)), (7, 1)));
        assert!(!hide_matches(Some((8, 1)), (7, 1)));
        assert!(hide_matches(Some((7, 1)), (7, 1)));
    }

    #[test]
    fn a_stale_heartbeat_hides_her() {
        let t0 = Instant::now();
        assert!(!hide_due(t0, t0 + Duration::from_secs(11), false, false));
        assert!(hide_due(t0, t0 + STALE, false, false));
        assert!(hide_due(t0, t0, true, false));
        assert!(hide_due(t0, t0, false, true));
        assert!(!heartbeat_due(false, t0, t0 + Duration::from_secs(60)));
        assert!(!heartbeat_due(true, t0, t0 + Duration::from_secs(4)));
        assert!(heartbeat_due(true, t0, t0 + HEARTBEAT));
        assert!(HEARTBEAT * 2 < STALE);
    }

    #[test]
    fn own_129_skipped_only_while_mirrored() {
        assert!(skip_own_129(true));
        assert!(!skip_own_129(false));
    }

    #[test]
    fn listen_only() {
        assert!(!report_line(MELINA_TALK_ESD, MELINA_TALK_BLOCK, true));
        assert!(report_line(MELINA_TALK_ESD, MELINA_TALK_BLOCK, false));
        assert!(report_line(1000, 0x0A00_0000, true));
        assert!(refuse_talk_start(Some(0x7FF0_0000), 0x7FF0_0000));
        assert!(!refuse_talk_start(Some(0x7FF0_0000), 0x7FF0_1000));
        assert!(!refuse_talk_start(None, 0x7FF0_0000));
        assert!(!refuse_talk_start(Some(0), 0));
    }

    #[test]
    fn teardown_removes_before_the_switch() {
        assert_eq!(teardown(false, true, Duration::ZERO), Teardown::Nothing);
        assert_eq!(teardown(true, true, Duration::from_millis(100)), Teardown::Remove);
        assert_eq!(teardown(true, true, Duration::from_secs(1)), Teardown::Stale);
        assert_eq!(teardown(true, false, Duration::ZERO), Teardown::Stale);
        assert_eq!(create_check(Duration::from_millis(500), false), Create::Wait);
        assert_eq!(create_check(Duration::from_millis(500), true), Create::Created);
        assert_eq!(create_check(CREATE_WITHIN, false), Create::Unarm);
    }

    #[test]
    fn host_relays_once() {
        assert!(relay(true, true, false));
        assert!(!relay(true, true, true));
        assert!(!relay(false, true, false));
        assert!(!relay(true, false, false));
    }

    #[test]
    fn npc_param_filter() {
        assert!(mirrored_npc(21_800_000));
        assert!(!mirrored_npc(21_800_001));
        assert!(!mirrored_npc(0));
    }

    #[test]
    fn show_and_hide_round_trip() {
        let s = Show {
            name: "a|b".to_string(),
            origin: 0xDEAD_BEEF_0011,
            steam: 0x0110_0001_0000_0001,
            seq: 3,
            esd: 1000,
            block: 0x0A00_0000,
            args: [2180, 21_800_000, 1, 3000, 20006, 1, 2.0f32.to_bits(), 1.047f32.to_bits()],
            pos: [1.5, -2.25, 300.0],
            spot: None,
        };
        let d = Show::decode(&s.encode()).expect("decodes");
        assert_eq!(d.name, "a b");
        assert_eq!((d.origin, d.steam, d.seq, d.esd, d.block, d.args, d.pos), (s.origin, s.steam, s.seq, s.esd, s.block, s.args, s.pos));
        assert_eq!(Show::decode("x|1|2|3"), None);
        assert_eq!(Show::decode(""), None);
        let h = Hide { name: "n".to_string(), origin: 0xAB, seq: 4, anim: DISMISS_ANIM, seconds: DISMISS_SECONDS, why: "her 129".to_string() };
        assert_eq!(Hide::decode(&h.encode()), Some(h));
        assert_eq!(Hide::decode("n|zz|1|1|1|x"), None);
        assert_eq!(Hide::decode("n|ab|1"), None);
    }

    // ---- spec 2026-12-08/08 ----

    fn spot(block: u32, local: [f32; 3], havok: [f32; 3], yaw: f32) -> Spot {
        Spot { block, local, havok, yaw }
    }

    fn near(a: [f32; 4], b: [f32; 3]) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() < 0.01)
    }

    const GAME_POS: [f32; 4] = [9.0, 9.0, 9.0, 1.0];
    const GAME_ROT: [f32; 4] = [0.0, 0.5, 0.0, 0.0];

    fn show_with(spot: Option<Spot>) -> Show {
        Show {
            name: "Tarnished".to_string(),
            origin: 0xDEAD_BEEF_0011,
            steam: 0x0110_0001_0000_0001,
            seq: 3,
            esd: 1000,
            block: 0x3C2A_2500,
            args: [2180, 21_800_000, 1, 3000, 20006, 1, 2.0f32.to_bits(), 1.047f32.to_bits()],
            pos: [5.25, -1.5, 23.75],
            spot,
        }
    }

    /// Same block: her spot here = own P + (her L - own B); the yaw is the sender's, x/z/w and the position's w kept.
    #[test]
    fn place_here_same_block() {
        // The sender: P (5.3, -1.3, 23.9), B (100, 50, 200) in block b; the game placed her at H (6.3, -1.3, 25.9).
        let b = 0x3C2A_2500;
        let sender = Own { block: b, local: [100.0, 50.0, 200.0], havok: [5.3, -1.3, 23.9] };
        let s = Spot::placed([6.3, -1.3, 25.9], 2.0, sender);
        assert!((s.local[0] - 101.0).abs() < 1e-4 && (s.local[2] - 202.0).abs() < 1e-4);
        // The receiver's Havok frame is shifted by (+10, 0, -4) against the sender's.
        let own = Own { block: b, local: [99.2, 50.1, 198.0], havok: [14.5, -1.2, 17.9] };
        let (pos, rot, via) = place_here(Some(own), Some(s), sender.havok, None, GAME_POS, GAME_ROT);
        assert_eq!(via, Via::Block);
        assert!(near(pos, [16.3, -1.3, 21.9]), "{pos:?}");
        assert_eq!(pos[3], 1.0);
        assert_eq!(rot, [0.0, 2.0, 0.0, 0.0]);
    }

    /// Neighbouring open-world tiles bridge on one grid; two tiles apart or another map do not.
    #[test]
    fn place_here_neighbouring_tiles() {
        // Her tile m60_42_37_00, own tile m60_42_36_00 (one tile north): her L z = 5 is 261 m above own z 0.
        let s = spot(0x3C2A_2500, [10.0, 0.0, 5.0], [0.0; 3], 1.0);
        let own = Own { block: 0x3C2A_2400, local: [10.0, 0.0, 250.0], havok: [1.0, 2.0, 3.0] };
        let (pos, _, via) = place_here(Some(own), Some(s), [0.0; 3], None, GAME_POS, GAME_ROT);
        assert_eq!(via, Via::Block);
        assert!(near(pos, [1.0, 2.0, 14.0]), "{pos:?}");
        assert!(bridgeable(0x3C2A_2500, 0x3C2B_2400));
        assert!(!bridgeable(0x3C2A_2600, 0x3C2A_2400));
        assert!(!bridgeable(0x3C2A_2500, 0x3D2A_2500));
        assert!(!bridgeable(0x0A00_0000, 0x0A01_0000));
        assert!(bridgeable(0x0A00_0000, 0x0A00_0000));
        // The moved helpers keep follow_host's answers: 5 m across a tile edge, another map not comparable.
        assert!((apart((0x3C2A_2400, [255.0, 0.0, 10.0]), (0x3C2B_2400, [3.0, 0.0, 6.0])).unwrap() - 5.66).abs() < 0.01);
        assert_eq!(apart((0x0A01_0000, [0.0; 3]), (0x3C2A_2400, [0.0; 3])), None);
    }

    /// Another map (no bridge): the sender as drawn here + (H - its P).
    #[test]
    fn place_here_other_map_uses_the_drawn_sender() {
        let s = spot(0x0A00_0000, [1.0, 2.0, 3.0], [6.0, 0.0, 8.0], -1.0);
        let own = Own { block: 0x0B00_0000, local: [0.0; 3], havok: [0.0; 3] };
        let (pos, rot, via) = place_here(Some(own), Some(s), [5.0, 0.0, 6.0], Some([105.0, 1.0, 206.0]), GAME_POS, GAME_ROT);
        assert_eq!(via, Via::Drawn);
        assert!(near(pos, [106.0, 1.0, 208.0]), "{pos:?}");
        assert_eq!(rot[1], -1.0);
        // No own place at all: the drawn sender still serves.
        assert_eq!(place_here(None, Some(s), [5.0, 0.0, 6.0], Some([0.0; 3]), GAME_POS, GAME_ROT).2, Via::Drawn);
    }

    /// Neither bridge, or no spot (an older sender): the game's own pick, untouched.
    #[test]
    fn place_here_without_a_sender_keeps_the_games_pick() {
        let s = spot(0x0A00_0000, [1.0, 2.0, 3.0], [6.0, 0.0, 8.0], 1.0);
        let own = Own { block: 0x0B00_0000, local: [0.0; 3], havok: [0.0; 3] };
        assert_eq!(place_here(Some(own), Some(s), [0.0; 3], None, GAME_POS, GAME_ROT), (GAME_POS, GAME_ROT, Via::Own));
        let same = Own { block: 0x0A00_0000, ..own };
        assert_eq!(place_here(Some(same), None, [0.0; 3], Some([1.0; 3]), GAME_POS, GAME_ROT), (GAME_POS, GAME_ROT, Via::Own));
        let bad = Spot { yaw: f32::NAN, ..s };
        assert_eq!(place_here(Some(same), Some(bad), [0.0; 3], None, GAME_POS, GAME_ROT).2, Via::Own);
        assert_eq!(Via::Own.word(), "own");
    }

    /// Only the position's xyz and the orientation's y are written.
    #[test]
    fn place_here_keeps_w_and_x_z() {
        let s = spot(0x0A00_0000, [1.0, 2.0, 3.0], [0.0; 3], 0.25);
        let own = Own { block: 0x0A00_0000, local: [0.0; 3], havok: [0.0; 3] };
        let (pos, rot, _) = place_here(Some(own), Some(s), [0.0; 3], None, [0.0, 0.0, 0.0, 7.0], [0.1, 0.2, 0.3, 0.4]);
        assert_eq!(pos, [1.0, 2.0, 3.0, 7.0]);
        assert_eq!(rot, [0.1, 0.25, 0.3, 0.4]);
    }

    #[test]
    fn show_round_trips_with_and_without_a_spot() {
        let s = spot(0x3C2A_2500, [101.25, -50.5, 202.0], [6.3, -1.3, 25.9], 2.345);
        let d = Show::decode(&show_with(Some(s)).encode()).expect("decodes");
        let got = d.spot.expect("spot");
        assert_eq!(got.block, s.block);
        for i in 0..3 {
            assert!((got.local[i] - s.local[i]).abs() <= 0.005 && (got.havok[i] - s.havok[i]).abs() <= 0.005);
        }
        assert!((got.yaw - s.yaw).abs() <= 0.0005);
        assert_eq!(d.pos, [5.25, -1.5, 23.75]);
        assert_eq!(d.name, "Tarnished");
        let none = Show::decode(&show_with(None).encode()).expect("decodes");
        assert_eq!(none.spot, None);
        assert_eq!(none, show_with(None));
        // An unreadable spot field counts as none.
        let text = format!("{}|zz,1", show_with(None).encode());
        assert_eq!(Show::decode(&text).map(|s| s.spot), Some(None));
        assert_eq!(Spot::decode("1,2,3"), None);
        assert_eq!(Spot::decode("1,2,3,4,5,6,7,8,9"), None);
    }

    /// Build 24's encoding (no trailing field, positions as Display floats) decodes with no spot; build 24's decoder
    /// (the same fields in order, the rest ignored) reads this build's text.
    #[test]
    fn a_build24_show_decodes_with_no_spot() {
        let b24 = "p|dead|110000100000001|3|1000|3c2a2500|884,14ca7c0,1,bb8,4e26,1,40000000,3f860419|5.3,-1.3,23.9";
        let d = Show::decode(b24).expect("decodes");
        assert_eq!(d.spot, None);
        assert_eq!(d.pos, [5.3, -1.3, 23.9]);
        let ours = show_with(Some(spot(0x3C2A_2500, [1.0; 3], [2.0; 3], 0.5))).encode();
        let fields: Vec<&str> = ours.split('|').collect();
        assert_eq!(fields.len(), 9, "build 24 reads the first eight fields");
        let pos: Vec<f32> = fields[7].split(',').map(|v| v.parse().expect("a float")).collect();
        assert_eq!(pos, vec![5.25, -1.5, 23.75]);
    }

    /// The widest numbers and a 16-character name of 3-byte characters: the text fits 256 bytes, the name is shortened
    /// on a character boundary and the spot comes through intact.
    #[test]
    fn worst_case_encode_fits_256_with_the_spot_intact() {
        let s = spot(u32::MAX, [-1.0e9, -99_999.99, -1.0e9], [-1.0e9, f32::NAN, -1.0e9], -3.0);
        let show = Show {
            name: "\u{3042}".repeat(16),
            origin: u64::MAX,
            steam: u64::MAX,
            seq: u32::MAX,
            esd: i32::MIN,
            block: u32::MAX,
            args: [u32::MAX; 8],
            pos: [-1.0e9, -1.0e9, f32::INFINITY],
            spot: Some(s),
        };
        let text = show.encode();
        assert!(text.len() <= crate::protocol::MAX_PROGRESS_NAME, "{}", text.len());
        let d = Show::decode(&text).expect("decodes");
        let got = d.spot.expect("spot intact");
        assert_eq!(got.block, u32::MAX);
        assert_eq!(got.local, [-100_000.0, -99_999.99, -100_000.0]);
        assert_eq!(got.havok, [-100_000.0, 0.0, -100_000.0]);
        assert!((got.yaw + 3.0).abs() < 0.001);
        assert!(d.name.chars().all(|c| c == '\u{3042}'));
        assert_eq!((d.origin, d.steam, d.seq, d.esd, d.block, d.args), (u64::MAX, u64::MAX, u32::MAX, i32::MIN, u32::MAX, [u32::MAX; 8]));
        // A real name with real numbers is never shortened.
        let real = show_with(Some(spot(0x3C2A_2500, [101.25, -50.5, 202.0], [6.3, -1.3, 25.9], 2.3)));
        assert_eq!(Show::decode(&real.encode()).map(|s| s.name), Some("Tarnished".to_string()));
    }

    /// The sender's first SHOW waits for its game's placement, takes her live spot when she already stands, and goes
    /// without a spot after a second (or at once with the switch off).
    #[test]
    fn the_sender_waits_for_its_spot_or_1_s() {
        let ms = Duration::from_millis;
        assert_eq!(first_show(true, false, false, ms(0)), FirstShow::Wait);
        assert_eq!(first_show(true, false, false, ms(999)), FirstShow::Wait);
        assert_eq!(first_show(true, false, false, SPOT_WAIT), FirstShow::NoSpot);
        assert_eq!(first_show(true, true, false, ms(30)), FirstShow::Placed);
        assert_eq!(first_show(true, true, true, ms(30)), FirstShow::Placed);
        assert_eq!(first_show(true, false, true, ms(30)), FirstShow::Live);
        assert_eq!(first_show(false, true, true, ms(0)), FirstShow::NoSpot);
    }

    /// Decision 4: an unarmed SHOW goes back to pending (with `melina_rearm`), the tried script is skipped; the drift
    /// line at +2 s, then per heartbeat, at most ten.
    #[test]
    fn rearm_and_drift_lines() {
        assert_eq!(unarmed(true), Unarmed::Pending);
        assert_eq!(unarmed(false), Unarmed::Done);
        assert!(arm_candidate(&[], 0x7000_0000));
        assert!(!arm_candidate(&[0x7000_0000], 0x7000_0000));
        assert!(arm_candidate(&[0x7000_0000], 0x7000_1000));
        let s = Duration::from_secs;
        assert!(!drift_due(None, false, true, 0));
        assert!(!drift_due(Some(s(1)), false, false, 0));
        assert!(drift_due(Some(DRIFT_FIRST), false, false, 0));
        assert!(!drift_due(Some(s(9)), true, false, 1));
        assert!(drift_due(Some(s(9)), true, true, 1));
        assert!(!drift_due(Some(s(9)), true, true, DRIFT_LINES));
        assert!((yaw_diff_deg(3.1, -3.1) - (6.2 - std::f32::consts::TAU).to_degrees()).abs() < 0.01);
        assert!((wrap_pi(7.0) - (7.0 - std::f32::consts::TAU)).abs() < 1e-5);
        assert_eq!(wrap_pi(f32::NAN), 0.0);
        assert!((dist([0.0; 3], [3.0, 4.0, 0.0]) - 5.0).abs() < 1e-6);
    }

    /// Review fix (decision 5): the sender reads her live spot on every update in the half second before a heartbeat
    /// (none before her creation), and a read older than a second is not sent.
    #[test]
    fn the_live_spot_is_read_before_each_beat() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        assert!(!live_read_due(true, t0, t0 + ms(4000)));
        assert!(live_read_due(true, t0, t0 + HEARTBEAT - LIVE_LEAD));
        assert!(live_read_due(true, t0, t0 + HEARTBEAT));
        assert!(!live_read_due(false, t0, t0 + HEARTBEAT));
        // A read at most a frame before the beat goes; a leftover older than LIVE_FRESH does not.
        assert!(live_fresh(ms(17)));
        assert!(live_fresh(LIVE_FRESH));
        assert!(!live_fresh(LIVE_FRESH + ms(1)));
        assert!(LIVE_LEAD < LIVE_FRESH && LIVE_LEAD < HEARTBEAT);
    }

    /// Review fix (R-a): a place whose local and Havok positions are one translation apart (both from the same position,
    /// as the coop side reads it through the game's own transform) bridges exactly wherever the watcher stands; a local
    /// taken from another body (the mount the refresh reads while riding, 0.4 m off) would shift her by that offset.
    #[test]
    fn a_consistent_place_bridges_exactly_wherever_the_watcher_stands() {
        let b = 0x3C2A_2500;
        let origin_here = [-90.0, -51.0, -180.0];
        let her = spot(b, [101.0, 50.0, 202.0], [6.3, -1.3, 25.9], 1.0);
        let want = [101.0 + origin_here[0], 50.0 + origin_here[1], 202.0 + origin_here[2]];
        for rider in [[14.5, -1.2, 17.9], [40.0, 3.0, -20.0]] {
            let own = Own { block: b, local: [rider[0] - origin_here[0], rider[1] - origin_here[1], rider[2] - origin_here[2]], havok: rider };
            assert!(near(place_here(Some(own), Some(her), [0.0; 3], None, GAME_POS, GAME_ROT).0, want));
            let mount = [rider[0] + 0.4, rider[1], rider[2]];
            let mixed = Own { local: [mount[0] - origin_here[0], mount[1] - origin_here[1], mount[2] - origin_here[2]], ..own };
            let off = place_here(Some(mixed), Some(her), [0.0; 3], None, GAME_POS, GAME_ROT).0;
            assert!((dist([off[0], off[1], off[2]], want) - 0.4).abs() < 1e-3);
        }
    }
}
