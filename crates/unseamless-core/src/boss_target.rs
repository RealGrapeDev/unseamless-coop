//! Who a boss fights: the pure decisions behind the cdylib's `boss_watch.rs` (docs/plans/2026-12-07c/04-boss-targets-
//! probe.md, live switches `boss_target_watch`, `boss_retarget`, `guest_in_battle`; PORT item 129).
//!
//! Static analysis of 2.7.2.0 (read-only; addresses and words only): a boss's current AI target is the object the
//! game's own getter `0x14033E830` returns for the boss's targeting system (ChrIns vtable +0x1D0 -> the ComManipulator
//! while the character's AI runs in this game, its +0xC0, +0xC950). A character target is a
//! `CSChrInsHandleTargetAccessor` holding the target's FieldInsHandle at +8, so a target is named by handle: this
//! game's own player, another player's copy, nothing, or something else (an object, a sound, a remembered spot, an
//! NPC). The EMEVD instruction 2004[16] clears a character's AI target (`0x1402CA4F0`: the targeting system's vtable
//! +0x18) and always goes on to 2004[20], the replan request (`0x1402CA830`: two "replan" marks the AI's own update
//! reads); both touch only that character's local AI state. These functions decide when the host's game runs that
//! pair, or the replan alone, on a boss of its own fight.
//!
//! Kept here so the rules are tested on the host; the cdylib only reads the target and calls the game's functions.

use std::time::Duration;

/// A clear runs at most this often per boss.
pub const CLEAR_EVERY: Duration = Duration::from_secs(2);
/// A boss that names the dead (or held) host again this soon after a clear re-picked it.
pub const REPICK_WINDOW: Duration = Duration::from_secs(1);
/// After this many re-picks in one death the clear stops for that death (the AI's own search keeps choosing it).
pub const REPICKS_MAX: u32 = 3;
/// A boss with no target this long gets the replan.
pub const NO_TARGET_FOR: Duration = Duration::from_secs(3);
/// A replan runs at most this often per boss.
pub const REPLAN_EVERY: Duration = Duration::from_secs(3);
/// Replans per boss fight.
pub const REPLANS_MAX: u32 = 10;
/// Nothing acts until this game's cutscene has been over this long (the end of a phase cutscene).
pub const CUTSCENE_QUIET: Duration = Duration::from_secs(1);

/// A boss's current AI target, as the host's game names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// This game's own player.
    ThisPlayer,
    /// Another player's copy in this game's player set.
    PeerCopy,
    /// No target.
    Nothing,
    /// A character that is neither (an NPC, a summon), an object, a sound or a remembered spot.
    Other,
    /// Not readable (a check failed, the boss is not run by this game's AI): nothing acts on it.
    Unknown,
}

/// What the host's game does to a boss this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    /// The game's 2004[16] pair: the target clear, then the replan.
    Clear,
    /// The game's 2004[20] replan alone.
    Replan,
    /// Nothing.
    Leave,
}

/// One boss's facts this frame (the inputs of [`retarget`]; a struct rather than thirteen arguments).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Facts {
    /// This game hosts the session.
    pub host: bool,
    /// In a session (Host or Client lobby).
    pub in_session: bool,
    /// Live switch `boss_retarget`.
    pub switch: bool,
    /// boss_rules' fight is on, or this player died in it and has not loaded since (`boss_watch::fight_bosses`: boss_rules
    /// drops its own fight mark at this player's 0 HP, the very case fix A is for).
    pub fight_on: bool,
    /// The boss is one of the fight's own bosses (boss_rules' fight boss handles).
    pub in_fight_bosses: bool,
    /// The boss itself is alive (HP above 0): a killed boss is never acted on.
    pub boss_alive: bool,
    /// docs/plans/2026-12-08/13 (decision 3): the boss is active, its handle in one of this game's boss bar slots now
    /// (a boss whose bar went down in the fight's 15 s tail, reset or left behind, is not). Only fix B (the lone
    /// replan) asks it.
    pub boss_active: bool,
    /// Same decision: this game's player is in the boss's fight (boss_rules' own fight mark, not boss_watch's latch).
    pub this_in_fight: bool,
    /// Its current target.
    pub target: Target,
    /// This game's player is dead (HP 0) or held by boss_rules.
    pub this_dead_or_held: bool,
    /// Another player lives in the fight (a living copy here, or a fresh place that says alive in a fight).
    pub other_alive_in_fight: bool,
    /// No cutscene on this game for [`CUTSCENE_QUIET`].
    pub cutscene_quiet_1s: bool,
    /// How long the boss has had no target (zero while it has one).
    pub no_target_for: Duration,
    /// Since this game last cleared this boss (`None`: never in this fight). Limits the clear ([`CLEAR_EVERY`]).
    pub since_last_clear: Option<Duration>,
    /// Since this game last asked this boss to replan, alone or as the clear's second call (`None`: never in this
    /// fight). Limits the lone replan ([`REPLAN_EVERY`]); a recent replan never holds a clear back.
    pub since_last_replan: Option<Duration>,
    /// Re-picks of the dead host after a clear in this death ([`repicked`]).
    pub repicks_this_death: u32,
    /// Replans of this boss in this fight.
    pub replans_this_fight: u32,
}

/// What to do to one boss (pure). Only on the host, in a session, with the switch on, in the fight, for one of the
/// fight's own bosses that is alive and with no cutscene for a second:
/// - a boss whose target is this (dead or held) player while another player lives in the fight gets the clear (at most
///   every [`CLEAR_EVERY`], and no more once it re-picked the dead player [`REPICKS_MAX`] times in this death);
/// - a boss with no target for [`NO_TARGET_FOR`] while any player lives in the fight gets the replan (at most every
///   [`REPLAN_EVERY`], [`REPLANS_MAX`] a fight);
/// - anything else (a living host the AI prefers, a peer copy, another target, an unreadable one) is left alone.
pub fn retarget(f: &Facts) -> Act {
    if !(f.host && f.in_session && f.switch && f.fight_on && f.in_fight_bosses && f.boss_alive && f.cutscene_quiet_1s) {
        return Act::Leave;
    }
    let waited = |since: Option<Duration>, every: Duration| since.is_none_or(|d| d >= every);
    match f.target {
        Target::ThisPlayer
            if f.this_dead_or_held
                && f.other_alive_in_fight
                && f.repicks_this_death < REPICKS_MAX
                && waited(f.since_last_clear, CLEAR_EVERY) =>
        {
            Act::Clear
        }
        Target::Nothing
            if fix_b_gate(f).is_none()
                && f.no_target_for >= NO_TARGET_FOR
                && f.replans_this_fight < REPLANS_MAX
                && waited(f.since_last_replan, REPLAN_EVERY) =>
        {
            Act::Replan
        }
        _ => Act::Leave,
    }
}

/// Why fix B (the lone replan of a boss with no target) is held back by docs/plans/2026-12-08/13 decision 3.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FixBSkip {
    /// The boss is not active: no boss bar slot holds it now.
    Inactive,
    /// No living player is in its fight (this player dead, held or out of the fight, and nobody else alive in it).
    NoPlayer,
}

impl FixBSkip {
    pub fn text(self) -> &'static str {
        match self {
            FixBSkip::Inactive => "inactive",
            FixBSkip::NoPlayer => "no player in its fight",
        }
    }
}

/// Fix B's gate (pure, docs/plans/2026-12-08/13 decision 3): only an active boss ([`Facts::boss_active`]) with a living
/// player in its fight (this player alive and in it, or another player alive in it) gets the lone replan. Build 24 asked
/// only "this player alive, or another alive" (5 replans on a reset field boss whose bar was down, both players gone).
pub fn fix_b_gate(f: &Facts) -> Option<FixBSkip> {
    if !f.boss_active {
        Some(FixBSkip::Inactive)
    } else if !((!f.this_dead_or_held && f.this_in_fight) || f.other_alive_in_fight) {
        Some(FixBSkip::NoPlayer)
    } else {
        None
    }
}

/// Whether fix B would have replanned this boss but [`fix_b_gate`] holds it back (pure; the skip line's test): the same
/// facts with the gate open give [`Act::Replan`].
pub fn fix_b_skipped(f: &Facts) -> Option<FixBSkip> {
    let why = fix_b_gate(f)?;
    let open = Facts { boss_active: true, this_in_fight: true, this_dead_or_held: false, ..*f };
    (f.target == Target::Nothing && retarget(&open) == Act::Replan).then_some(why)
}

/// docs/plans/2026-12-08/13 decision 4: whether a boss's target is the dead, held guest copy while this (host) player
/// lives (pure): the host in a session, the fight on, the boss alive, its target a peer copy at HP 0 whose player's fresh
/// place message says dead (held). PORT item 129's R1b (does the AI's own search keep a 0 HP PlayerIns?) is not
/// settled, so the host only logs this case ([`PEER_CLEAR_BUILT`]); a copy above 0 HP with its death flag still set
/// (a revived copy) never counts.
pub fn dead_peer_target(host_in_session: bool, fight_on: bool, boss_alive: bool, target: Target, copy_hp: Option<i32>, copy_held: bool, this_alive: bool) -> bool {
    host_in_session && fight_on && boss_alive && target == Target::PeerCopy && copy_hp.is_some_and(|h| h <= 0) && copy_held && this_alive
}

/// Decision 4's clear and replan for [`dead_peer_target`] is built only once R1b is settled (PORT items 129, 155):
/// build 25 logs the case only.
pub const PEER_CLEAR_BUILT: bool = false;

/// Whether this frame's target is a re-pick of the dead host (pure): this player again within [`REPICK_WINDOW`] of a
/// clear (`since_clear`) that has not counted a re-pick yet (`counted`).
pub fn repicked(target: Target, since_clear: Option<Duration>, counted: bool) -> bool {
    target == Target::ThisPlayer && !counted && since_clear.is_some_and(|d| d <= REPICK_WINDOW)
}

/// Fix D's rule (pure): on a guest in a session with the switch on, while the fight is on, the guest alive and in the
/// fight's map, its own player is kept in battle. (Built only if research names the game's setter; PORT item 129.)
pub fn keep_in_battle(guest: bool, in_session: bool, switch: bool, fight_on: bool, alive: bool, in_fight_map: bool) -> bool {
    guest && in_session && switch && fight_on && alive && in_fight_map
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: fn(u64) -> Duration = Duration::from_secs;

    fn base(target: Target) -> Facts {
        Facts {
            host: true,
            in_session: true,
            switch: true,
            fight_on: true,
            in_fight_bosses: true,
            boss_alive: true,
            boss_active: true,
            this_in_fight: true,
            target,
            this_dead_or_held: true,
            other_alive_in_fight: true,
            cutscene_quiet_1s: true,
            no_target_for: Duration::ZERO,
            since_last_clear: None,
            since_last_replan: None,
            repicks_this_death: 0,
            replans_this_fight: 0,
        }
    }

    #[test]
    fn retarget_table() {
        let targets = [Target::ThisPlayer, Target::PeerCopy, Target::Nothing, Target::Other, Target::Unknown];
        // (dead or held, another alive)
        let states = [(false, false), (false, true), (true, false), (true, true)];
        for host in [false, true] {
            for target in targets {
                for (dead, other) in states {
                    for quiet in [false, true] {
                        let f = Facts {
                            host,
                            target,
                            this_dead_or_held: dead,
                            other_alive_in_fight: other,
                            cutscene_quiet_1s: quiet,
                            no_target_for: S(5),
                            ..base(target)
                        };
                        let want = match (host && quiet, target) {
                            (false, _) => Act::Leave,
                            (true, Target::ThisPlayer) if dead && other => Act::Clear,
                            (true, Target::Nothing) if !dead || other => Act::Replan,
                            _ => Act::Leave,
                        };
                        assert_eq!(retarget(&f), want, "host {host} {target:?} dead {dead} other {other} quiet {quiet}");
                    }
                }
            }
        }
        // Every other gate closes it.
        for f in [
            Facts { in_session: false, ..base(Target::ThisPlayer) },
            Facts { switch: false, ..base(Target::ThisPlayer) },
            Facts { fight_on: false, ..base(Target::ThisPlayer) },
            Facts { in_fight_bosses: false, ..base(Target::ThisPlayer) },
            Facts { boss_alive: false, ..base(Target::ThisPlayer) },
            Facts { boss_alive: false, no_target_for: S(9), this_dead_or_held: false, ..base(Target::Nothing) },
        ] {
            assert_eq!(retarget(&f), Act::Leave);
        }
        assert_eq!(retarget(&base(Target::ThisPlayer)), Act::Clear);
    }

    #[test]
    fn never_on_a_living_hosts_own_target() {
        let f = Facts { this_dead_or_held: false, ..base(Target::ThisPlayer) };
        assert_eq!(retarget(&f), Act::Leave);
        let f = Facts { this_dead_or_held: false, other_alive_in_fight: false, ..base(Target::ThisPlayer) };
        assert_eq!(retarget(&f), Act::Leave);
        // A peer copy (alive or not) is the AI's own choice too.
        assert_eq!(retarget(&base(Target::PeerCopy)), Act::Leave);
        // Dead host, nobody else alive: the clear would only find nothing.
        let f = Facts { other_alive_in_fight: false, ..base(Target::ThisPlayer) };
        assert_eq!(retarget(&f), Act::Leave);
    }

    #[test]
    fn a_clear_waits_2_s_and_stops_after_three_repicks() {
        let f = |since: Option<Duration>, repicks: u32| Facts { since_last_clear: since, repicks_this_death: repicks, ..base(Target::ThisPlayer) };
        assert_eq!(retarget(&f(None, 0)), Act::Clear);
        assert_eq!(retarget(&f(Some(Duration::from_millis(1_999)), 0)), Act::Leave);
        assert_eq!(retarget(&f(Some(S(2)), 0)), Act::Clear);
        // A re-pick within a second of the clear counts once.
        assert!(repicked(Target::ThisPlayer, Some(Duration::from_millis(400)), false));
        assert!(!repicked(Target::ThisPlayer, Some(Duration::from_millis(400)), true));
        assert!(!repicked(Target::ThisPlayer, Some(Duration::from_millis(1_001)), false));
        assert!(!repicked(Target::PeerCopy, Some(Duration::from_millis(400)), false));
        assert!(!repicked(Target::ThisPlayer, None, false));
        // Three re-picks in one death: stopped for it, whatever the wait.
        assert_eq!(retarget(&f(Some(S(2)), 2)), Act::Clear);
        assert_eq!(retarget(&f(Some(S(2)), REPICKS_MAX)), Act::Leave);
        assert_eq!(retarget(&f(Some(S(60)), REPICKS_MAX)), Act::Leave);
        // A simulated death: the AI names the dead host again 0.5 s after every clear.
        let (mut repicks, mut clears, mut last, mut counted) = (0u32, 0u32, None::<u64>, false);
        for ms in (0..20_000u64).step_by(100) {
            let since = last.map(|l| Duration::from_millis(ms - l));
            let target = if since.is_none_or(|d| d >= Duration::from_millis(500)) { Target::ThisPlayer } else { Target::Nothing };
            if repicked(target, since, counted) {
                repicks += 1;
                counted = true;
            }
            if retarget(&Facts { target, ..f(since, repicks) }) == Act::Clear {
                clears += 1;
                last = Some(ms);
                counted = false;
            }
        }
        assert_eq!(clears, REPICKS_MAX);
        assert_eq!(repicks, REPICKS_MAX);
    }

    #[test]
    fn replan_after_3_s_without_target_at_most_10_a_fight() {
        let f = |none_for: u64, since: Option<u64>, replans: u32| Facts {
            this_dead_or_held: false,
            other_alive_in_fight: false,
            no_target_for: Duration::from_millis(none_for),
            since_last_replan: since.map(Duration::from_millis),
            replans_this_fight: replans,
            ..base(Target::Nothing)
        };
        assert_eq!(retarget(&f(2_999, None, 0)), Act::Leave);
        assert_eq!(retarget(&f(3_000, None, 0)), Act::Replan);
        assert_eq!(retarget(&f(9_000, Some(2_999), 1)), Act::Leave);
        assert_eq!(retarget(&f(9_000, Some(3_000), 1)), Act::Replan);
        assert_eq!(retarget(&f(9_000, Some(3_000), REPLANS_MAX - 1)), Act::Replan);
        assert_eq!(retarget(&f(9_000, Some(60_000), REPLANS_MAX)), Act::Leave);
        // Nobody alive in the fight: no replan.
        let dead = Facts { this_dead_or_held: true, ..f(9_000, None, 0) };
        assert_eq!(retarget(&dead), Act::Leave);
        // The dead host with a living guest: replan.
        let guest_lives = Facts { this_dead_or_held: true, other_alive_in_fight: true, ..f(9_000, None, 0) };
        assert_eq!(retarget(&guest_lives), Act::Replan);
        // During or within a second of a cutscene: nothing.
        assert_eq!(retarget(&Facts { cutscene_quiet_1s: false, ..f(9_000, None, 0) }), Act::Leave);
        // A simulated fight: a boss with no target for 60 s gets 10 replans, 3 s apart.
        let (mut n, mut last) = (0u32, None::<u64>);
        for ms in (0..60_000u64).step_by(100) {
            if retarget(&f(ms + 3_000, last.map(|l| ms - l), n)) == Act::Replan {
                n += 1;
                last = Some(ms);
            }
        }
        assert_eq!(n, REPLANS_MAX);
    }

    #[test]
    fn a_clear_and_a_replan_keep_their_own_limits() {
        // A lone replan 0.3 s ago (fix B) never holds back the clear when the host dies (the review's scenario).
        let f = Facts { since_last_replan: Some(Duration::from_millis(300)), ..base(Target::ThisPlayer) };
        assert_eq!(retarget(&f), Act::Clear);
        // A clear 0.5 s ago does not hold back a replan by the clear's 2 s, only the replan's own 3 s (the clear's pair
        // replanned too).
        let none = |clear: Option<u64>, replan: Option<u64>| Facts {
            this_dead_or_held: false,
            no_target_for: S(5),
            since_last_clear: clear.map(Duration::from_millis),
            since_last_replan: replan.map(Duration::from_millis),
            ..base(Target::Nothing)
        };
        assert_eq!(retarget(&none(Some(500), None)), Act::Replan);
        assert_eq!(retarget(&none(Some(500), Some(500))), Act::Leave);
        assert_eq!(retarget(&none(Some(500), Some(3_000))), Act::Replan);
        // The clear's own 2 s still holds with any replan time.
        let f = Facts { since_last_clear: Some(Duration::from_millis(1_500)), since_last_replan: Some(S(60)), ..base(Target::ThisPlayer) };
        assert_eq!(retarget(&f), Act::Leave);
        // A killed boss is left alone, whatever its target.
        for target in [Target::ThisPlayer, Target::Nothing] {
            assert_eq!(retarget(&Facts { boss_alive: false, no_target_for: S(9), ..base(target) }), Act::Leave);
        }
    }

    /// docs/plans/2026-12-08/13 decision 3: fix B only for an active boss with a living player in its fight (build 24's
    /// log: 5 replans on a reset field boss, its bar down, both players gone).
    #[test]
    fn fix_b_needs_an_active_boss_with_a_player() {
        let none = |active: bool, in_fight: bool, dead: bool, other: bool| Facts {
            boss_active: active,
            this_in_fight: in_fight,
            this_dead_or_held: dead,
            other_alive_in_fight: other,
            no_target_for: S(5),
            ..base(Target::Nothing)
        };
        // Active, this player alive in the fight: replan.
        assert_eq!(retarget(&none(true, true, false, false)), Act::Replan);
        assert_eq!(fix_b_skipped(&none(true, true, false, false)), None);
        // Active, only the other player alive in it: replan.
        assert_eq!(retarget(&none(true, false, true, true)), Act::Replan);
        // The live case: the bar down (inactive), both gone.
        assert_eq!(retarget(&none(false, true, false, false)), Act::Leave);
        assert_eq!(fix_b_skipped(&none(false, true, false, false)), Some(FixBSkip::Inactive));
        assert_eq!(fix_b_skipped(&none(false, false, false, true)), Some(FixBSkip::Inactive));
        // Active, but this player is out of the fight and nobody else alive in it.
        assert_eq!(retarget(&none(true, false, false, false)), Act::Leave);
        assert_eq!(fix_b_skipped(&none(true, false, false, false)), Some(FixBSkip::NoPlayer));
        // Dead host, nobody else alive: no player.
        assert_eq!(fix_b_gate(&none(true, true, true, false)), Some(FixBSkip::NoPlayer));
        // No skip line when fix B would not have acted anyway (too soon, or a target).
        assert_eq!(fix_b_skipped(&Facts { no_target_for: S(1), ..none(false, true, false, false) }), None);
        assert_eq!(fix_b_skipped(&Facts { target: Target::Other, ..none(false, true, false, false) }), None);
        assert_eq!(fix_b_skipped(&Facts { switch: false, ..none(false, true, false, false) }), None);
        // Fix A (the clear of a boss on the dead host) is not gated by it.
        let a = Facts { boss_active: false, this_in_fight: false, ..base(Target::ThisPlayer) };
        assert_eq!(retarget(&a), Act::Clear);
        assert_eq!(FixBSkip::Inactive.text(), "inactive");
        assert_eq!(FixBSkip::NoPlayer.text(), "no player in its fight");
    }

    /// docs/plans/2026-12-08/13 decision 4: only a peer copy at HP 0 that is held, while the host lives; log only.
    #[test]
    fn a_dead_held_peer_target_is_named_only() {
        let yes = |hp: Option<i32>, held: bool, alive: bool, target: Target| dead_peer_target(true, true, true, target, hp, held, alive);
        assert!(yes(Some(0), true, true, Target::PeerCopy));
        assert!(yes(Some(-5), true, true, Target::PeerCopy));
        // Build 24's 100 "dead" lines: a revived copy at HP 522 with its death flag still set.
        assert!(!yes(Some(522), true, true, Target::PeerCopy));
        assert!(!yes(None, true, true, Target::PeerCopy));
        // Not held (no fresh place saying dead): the game's own death of the copy, left alone.
        assert!(!yes(Some(0), false, true, Target::PeerCopy));
        // The host dead too: that is fix A's case or a wipe.
        assert!(!yes(Some(0), true, false, Target::PeerCopy));
        assert!(!yes(Some(0), true, true, Target::ThisPlayer));
        assert!(!dead_peer_target(false, true, true, Target::PeerCopy, Some(0), true, true));
        assert!(!dead_peer_target(true, false, true, Target::PeerCopy, Some(0), true, true));
        assert!(!dead_peer_target(true, true, false, Target::PeerCopy, Some(0), true, true));
        const { assert!(!PEER_CLEAR_BUILT) };
    }

    #[test]
    fn keep_in_battle_table() {
        for guest in [false, true] {
            for fight in [false, true] {
                for alive in [false, true] {
                    for map in [false, true] {
                        assert_eq!(keep_in_battle(guest, true, true, fight, alive, map), guest && fight && alive && map);
                    }
                }
            }
        }
        assert!(!keep_in_battle(true, false, true, true, true, true));
        assert!(!keep_in_battle(true, true, false, true, true, true));
    }
}
