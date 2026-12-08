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
    /// The sending player's position when she was spawned (the receiver logs how far she was placed from it).
    pub pos: [f32; 3],
}

impl Show {
    /// The `who` text of the progress message (`|` separated; the name first, as every progress message).
    pub fn encode(&self) -> String {
        let args: Vec<String> = self.args.iter().map(|a| format!("{a:x}")).collect();
        format!(
            "{}|{:x}|{:x}|{}|{}|{:x}|{}|{},{},{}",
            self.name.replace('|', " "),
            self.origin,
            self.steam,
            self.seq,
            self.esd,
            self.block,
            args.join(","),
            self.pos[0],
            self.pos[1],
            self.pos[2]
        )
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
        Some(Show { name, origin, steam, seq, esd, block, args, pos })
    }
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
}
