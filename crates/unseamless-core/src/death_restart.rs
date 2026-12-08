//! A death restart's go-home is never skipped (docs/plans/2026-12-07b/03-death-restart-never-skipped.md, PORT item
//! 122): the pure decisions. The cdylib's go-home hook (solo_rules), the death sequence's first step (boss_rules), the
//! story move (follow_host) and the place sent to the others (respawn_target) drive them.
//!
//! Test 8 (build 22, the owner's host): the Chapel of Anticipation holds the world owner at 1 HP, so a fall left the
//! host at 1 HP while the game ran its real death; the host's death kick (`0x1405A89A0`) then called the go-home
//! wrapper (`0x140596450`) once, the gate read "alive" (HP > 0) and skipped it, and the game never asked again: the
//! host stood in the death fall until it quit to the menu. A death restart is now recognised by two signals:
//! - (a) a charted caller: the return address of the wrapper's call inside the host's death kick or the phantom
//!   death go-home (`0x1405A9330`), each checked at install, each on its own ([`DEATH_SITE_RVAS`]; the check runs before
//!   any hook goes onto those functions: boss_rules hooks `0x1405A9330`'s entry as its "death step (guest)");
//! - (b) this player's own death sequence seen in this load, recently, at 0 HP or (the world owner in a scripted-loss
//!   map only) at the HP floor ([`HP_FLOOR`]) with no other player dead ([`own_death_start`], [`own_death_pending`]);
//!   never for the boss-clear handler's call ([`BOSS_CLEAR_RET_RVA`]: a living player's boss-clear go-home stays
//!   skipped).
//!
//! Static analysis of 2.7.2.0 (read-only; PORT item 122): the call at `0x1405A8CD8` (return `0x1405A8CDD`) lies inside
//! `0x1405A89A0`..`0x1405A8D9A` right after its call of the return target `0x140595BF0`; the call at `0x1405A93C8`
//! (return `0x1405A93CD`) inside `0x1405A9330`..`0x1405A93F0`; the boss-clear handler's at `0x140598BD8` (return
//! `0x140598BDD`) inside `0x140598B70`..`0x140598BEA`. All three are `E8` calls of `0x140596450`.

use std::time::Duration;

/// The go-home wrapper the death sites call (`0x140596450`, as an image offset).
pub const GO_HOME_WRAPPER_RVA: usize = 0x59_6450;
/// The return addresses (image offsets) of the wrapper's calls in a death restart: the host's death kick, the phantom
/// (guest) death go-home.
pub const DEATH_SITE_RVAS: [usize; 2] = [0x5A_8CDD, 0x5A_93CD];
/// The functions those calls lie in (their entries, from the exception table).
pub const DEATH_SITE_FN_RVAS: [usize; 2] = [0x5A_89A0, 0x5A_9330];
/// The return address of the boss-clear return handler's call (`0x140598B70`): a living player's go-home, never a
/// death restart.
pub const BOSS_CLEAR_RET_RVA: usize = 0x59_8BDD;
/// The HP a world owner is held at by a scripted-loss map (the Chapel: "own hp -48", 49 -> 1, then "hp 1/396").
pub const HP_FLOOR: i32 = 1;
/// Calls of the death sequence's first step this close together are one sequence (the game polls it every frame).
pub const SEQUENCE_GAP: Duration = Duration::from_secs(2);
/// Signal (b) holds this long after the last first-step call of this player's own death (test 8: the kick came 5.3 s
/// after the sequence began).
pub const OWN_DEATH_FRESH: Duration = Duration::from_secs(30);
/// The watchdog: this long after this player's own death began (not held, no load), the restart is called stuck.
pub const STUCK_AFTER: Duration = Duration::from_secs(10);
/// 2026-12-07c (spec 05, decision 8): the watchdog's limit while every other player reads down (a wipe: the guest's
/// go-home waits for "everyone is down", G4's near-miss came 10 s after its death, 0.6 s before its go-home ran).
pub const STUCK_AFTER_ALL_DOWN: Duration = Duration::from_secs(20);
/// A guest's own story move: its respawn point became the post-loss grace within this long of its own death's start
/// (either side). Test 8's guest (G1): the host's fall made the guest's own event set it 2.45 s BEFORE the event killed
/// the guest (the host moved first: held, build 22); the host's own fall: HP first, the flag and the respawn point
/// within the next frames.
pub const STORY_LEAD: Duration = Duration::from_secs(1);

/// Whether a go-home's return address is one of the charted death sites whose own install check passed (`sites_ok[i]`
/// for [`DEATH_SITE_RVAS`]`[i]`: one site failing its check never turns off the other).
pub fn is_death_site(ret_rva: usize, sites_ok: [bool; 2]) -> bool {
    DEATH_SITE_RVAS.iter().zip(sites_ok).any(|(site, ok)| ok && *site == ret_rva)
}

/// Whether a go-home is a death restart: a charted death site (a), or this player's own death seen (b) unless the
/// caller is the boss-clear handler.
pub fn death_restart(ret_rva: usize, sites_ok: [bool; 2], own_death_seen: bool) -> bool {
    is_death_site(ret_rva, sites_ok) || (own_death_seen && ret_rva != BOSS_CLEAR_RET_RVA)
}

/// The install check of one charted death site: what failed, for its warn line (`None`: the site is used). `call_ok`:
/// the five bytes before the return address are an `E8` call of the go-home wrapper; `entry_ok`: its function's entry
/// reads as charted (read before any hook goes onto it).
pub fn site_check_failure(call_ok: bool, entry_ok: bool) -> Option<&'static str> {
    match (call_ok, entry_ok) {
        (true, true) => None,
        (false, _) => Some("call"),
        (true, false) => Some("entry"),
    }
}

/// Whether the go-home is skipped: armed, in a co-op session, this player alive, not a pseudo-multiplayer trip and not
/// a death restart. Without `death_restart` this is build 22's rule.
pub fn go_home_skip(armed: bool, in_session: bool, alive: bool, pseudo_trip: bool, death_restart: bool) -> bool {
    armed && in_session && alive && !pseudo_trip && !death_restart
}

/// Why a go-home that is not skipped runs, for its line (first reason that applies).
pub fn run_reason(armed: bool, in_session: bool, alive: bool, pseudo_trip: bool, death_restart: bool) -> &'static str {
    if !armed {
        "not armed"
    } else if !in_session {
        "not in a session"
    } else if !alive {
        "dead"
    } else if pseudo_trip {
        "pseudo-multiplayer trip"
    } else if death_restart {
        "a death restart"
    } else {
        "skipped"
    }
}

/// Whether a warp is a living player's trip (travel together): a death warp never is.
pub fn warp_is_living_trip(alive: bool, death_warp: bool) -> bool {
    alive && !death_warp
}

/// What a death restart means for the others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeathMove {
    /// A plain death: nobody follows.
    None,
    /// The host's death restart in a scripted-loss map with its own story move set: the story's move (a living guest
    /// follows, a held guest is released there).
    HostStory,
    /// A guest's own death after the boss there was beaten, with its own story move set: it moves on by itself, the
    /// host is told.
    GuestStory,
}

/// [`DeathMove`] from the death's facts. `own_story_set`: this game's own respawn point (`GameMan+0xB60`) became the
/// map's post-loss grace since the last load ([`story_set`]).
pub fn death_move(host: bool, scripted_loss_map: bool, boss_beaten: bool, own_story_set: bool) -> DeathMove {
    if !scripted_loss_map || !own_story_set {
        DeathMove::None
    } else if host {
        DeathMove::HostStory
    } else if boss_beaten {
        DeathMove::GuestStory
    } else {
        DeathMove::None
    }
}

/// Whether a guest's death may be held as today (the other hold rules still apply): false only for a guest's own
/// story move after the scripted-loss boss was beaten (owner decision 6). The Scion's normal loss (boss not beaten)
/// is held as before.
pub fn guest_held(scripted_loss_map: bool, boss_beaten: bool, own_story_set: bool, client: bool) -> bool {
    !(client && death_move(false, scripted_loss_map, boss_beaten, own_story_set) == DeathMove::GuestStory)
}

/// Whether a call of the death sequence's first step is this player's own death: dead (HP 0 or less), or at the HP
/// floor with no other player dead where the floor exists (`floor_here`: the world owner, lobby Host or no session, in
/// a scripted-loss map). A living player above the floor is not (test 8: the guest's game called the first step for the
/// host's fall with the guest at full HP and the host's copy still alive at 1 HP; build 22 logs also show calls right
/// after a load, before the others' copies were active), nor a guest or a player elsewhere who happens to be at 1 HP
/// when another player's death starts (that call is the other player's).
pub fn own_death_start(hp: Option<i32>, other_dead: bool, floor_here: bool) -> bool {
    match hp {
        Some(hp) if hp <= 0 => true,
        Some(hp) => floor_here && hp <= HP_FLOOR && !other_dead,
        None => false,
    }
}

/// Whether this guest's story move came with its own death (owner decision 6): its respawn point became the post-loss
/// grace (`story_at`, first seen in this load) within [`STORY_LEAD`] of this player's own death's start
/// (`death_began`), either side. Set long before (the host's fall made the guest's own event set it, then kill the
/// guest 2.45 s later: the host moved first) or long after (a held dead guest's event at the host's later fall), it is
/// not this guest's own move: the death is held as build 22 and the host's "H|" releases it quietly.
pub fn story_came_with_own_death(story_at: Option<std::time::Instant>, death_began: Option<std::time::Instant>) -> bool {
    match (story_at, death_began) {
        (Some(s), Some(d)) => s.saturating_duration_since(d).max(d.saturating_duration_since(s)) <= STORY_LEAD,
        _ => false,
    }
}

/// Whether a first-step call begins a new sequence (`since_last`: time since the previous call, `None` = none yet).
pub fn new_sequence(since_last: Option<Duration>) -> bool {
    since_last.is_none_or(|d| d > SEQUENCE_GAP)
}

/// Whether signal (b) holds: the mark was set in the current load (`mark_load`: the load it was set in, `None` = none)
/// and its last call is recent.
pub fn own_death_pending(mark_load: Option<u32>, current_load: u32, since_last_call: Option<Duration>) -> bool {
    mark_load == Some(current_load) && since_last_call.is_some_and(|d| d <= OWN_DEATH_FRESH)
}

/// Whether this game's own story move is set: its respawn point reads the map's post-loss grace now and did not at the
/// start of the load.
pub fn story_set(respawn_now: u32, respawn_at_load: u32, post_loss_grace: u32) -> bool {
    post_loss_grace != 0 && respawn_now == post_loss_grace && respawn_at_load != post_loss_grace
}

/// Where a `call rel32` whose next instruction is at `ret` goes.
pub fn call_target(ret: usize, rel32: i32) -> usize {
    ret.wrapping_add_signed(rel32 as isize)
}

/// Whether a charted death site reads as a call of the go-home wrapper: `E8` five bytes before the return address,
/// with its target the wrapper.
pub fn site_calls_go_home(opcode: u8, ret: usize, rel32: i32, wrapper: usize) -> bool {
    opcode == 0xE8 && call_target(ret, rel32) == wrapper
}

/// The watchdog's verdict: this player's own death has run `unheld_for` without a hold, no load came, and it was not
/// reported yet. 2026-12-07c (spec 05): `others_down` (every other player reads down) waits [`STUCK_AFTER_ALL_DOWN`].
pub fn stuck_due(unheld_for: Duration, loaded: bool, held: bool, reported: bool, others_down: bool) -> bool {
    let limit = if others_down { STUCK_AFTER_ALL_DOWN } else { STUCK_AFTER };
    !loaded && !held && !reported && unheld_for >= limit
}

/// Whether this player's place goes out as dead (respawn_target; cross review of the merged batch): the switch on, this
/// player's own death pending (signal (b)) AND its death restart's go-home already ran in this load. A bare HP-floor mark
/// is not enough: in the Scion's normal scripted loss the host, held at 1 HP, can be marked by the first step's calls
/// for the GUEST's death before the guest's copy reads dead; sending "dead" then would make the held guest drop the
/// host's cutscene move ("the traveller is down") and stay spectating until the mark aged out (up to
/// [`OWN_DEATH_FRESH`]). Before its go-home runs the place goes out alive, as in build 22.
pub fn place_says_dead(switch_on: bool, own_death_pending: bool, restart_ran_this_load: bool) -> bool {
    switch_on && own_death_pending && restart_ran_this_load
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Test 8: the host's death kick at HP 1 in a session.
    #[test]
    fn the_test_8_host_runs() {
        let restart = death_restart(0x5A_8CDD, [true, true], false);
        assert!(restart);
        assert!(!go_home_skip(true, true, true, false, restart));
        assert_eq!(run_reason(true, true, true, false, restart), "a death restart");
        // Build 22's rule (no death restart): skipped.
        assert!(go_home_skip(true, true, true, false, false));
    }

    #[test]
    fn the_phantom_death_site_runs() {
        let restart = death_restart(0x5A_93CD, [true, true], false);
        assert!(restart);
        assert!(!go_home_skip(true, true, true, false, restart));
    }

    #[test]
    fn a_boss_clear_go_home_of_a_living_guest_is_still_skipped() {
        let restart = death_restart(BOSS_CLEAR_RET_RVA, [true, true], false);
        assert!(!restart);
        assert!(go_home_skip(true, true, true, false, restart));
        // Not even with a stray own-death mark: the boss-clear handler is never a death restart.
        assert!(!death_restart(BOSS_CLEAR_RET_RVA, [true, true], true));
        assert!(go_home_skip(true, true, true, false, death_restart(BOSS_CLEAR_RET_RVA, [true, true], true)));
    }

    #[test]
    fn the_own_death_signal_runs_without_a_charted_site() {
        assert!(death_restart(0x12_3456, [true, true], true));
        assert!(death_restart(0x12_3456, [false, false], true));
        assert!(!death_restart(0x12_3456, [true, true], false));
        assert!(!go_home_skip(true, true, true, false, death_restart(0x12_3456, [true, true], true)));
    }

    #[test]
    fn a_dead_player_and_the_solo_case_run_as_today() {
        // Dead: never skipped, whatever the signals.
        assert!(!go_home_skip(true, true, false, false, false));
        assert_eq!(run_reason(true, true, false, false, false), "dead");
        // Out of a session: never skipped.
        assert!(!go_home_skip(true, false, true, false, false));
        assert_eq!(run_reason(true, false, true, false, false), "not in a session");
        // Not armed, a pseudo-multiplayer trip: as today.
        assert!(!go_home_skip(false, true, true, false, false));
        assert_eq!(run_reason(false, true, true, false, false), "not armed");
        assert!(!go_home_skip(true, true, true, true, false));
        assert_eq!(run_reason(true, true, true, true, false), "pseudo-multiplayer trip");
    }

    #[test]
    fn sites_off_after_a_failed_check_leave_only_the_own_death_signal() {
        for site in DEATH_SITE_RVAS {
            assert!(is_death_site(site, [true, true]));
            assert!(!is_death_site(site, [false, false]));
            assert!(!death_restart(site, [false, false], false));
            assert!(death_restart(site, [false, false], true));
        }
        // The function entries are not return addresses.
        for f in DEATH_SITE_FN_RVAS {
            assert!(!is_death_site(f, [true, true]));
        }
    }

    /// Review of spec 03 (finding 1): boss_rules hooks the phantom death go-home's entry; one site failing its check
    /// never turns the other off (the host's death kick is still a death restart), and the check names what failed.
    #[test]
    fn one_failed_site_leaves_the_other() {
        assert!(is_death_site(DEATH_SITE_RVAS[0], [true, false]));
        assert!(!is_death_site(DEATH_SITE_RVAS[1], [true, false]));
        assert!(!is_death_site(DEATH_SITE_RVAS[0], [false, true]));
        assert!(is_death_site(DEATH_SITE_RVAS[1], [false, true]));
        // Test 9 row 4: the guest dead and held (other_dead), the host at the floor: signal (b) is not set, (a) runs it.
        assert!(!own_death_start(Some(1), true, true));
        assert!(death_restart(DEATH_SITE_RVAS[0], [true, false], false));
        assert!(!go_home_skip(true, true, true, false, death_restart(DEATH_SITE_RVAS[0], [true, false], false)));
        assert_eq!(site_check_failure(true, true), None);
        assert_eq!(site_check_failure(false, true), Some("call"));
        assert_eq!(site_check_failure(false, false), Some("call"));
        assert_eq!(site_check_failure(true, false), Some("entry"));
    }

    #[test]
    fn a_death_warp_is_not_a_living_trip() {
        assert!(warp_is_living_trip(true, false));
        assert!(!warp_is_living_trip(true, true));
        assert!(!warp_is_living_trip(false, true));
        assert!(!warp_is_living_trip(false, false));
    }

    #[test]
    fn death_move_table() {
        for host in [true, false] {
            for map in [true, false] {
                for beaten in [true, false] {
                    for story in [true, false] {
                        let want = if !map || !story {
                            DeathMove::None
                        } else if host {
                            DeathMove::HostStory
                        } else if beaten {
                            DeathMove::GuestStory
                        } else {
                            DeathMove::None
                        };
                        assert_eq!(death_move(host, map, beaten, story), want, "host {host} map {map} beaten {beaten} story {story}");
                    }
                }
            }
        }
        // Test 8's host (HP-floor death in the Chapel, after the win): the story's move.
        assert_eq!(death_move(true, true, true, true), DeathMove::HostStory);
        // A host's death in the Chapel with no story move set (the revisit): a plain death.
        assert_eq!(death_move(true, true, true, false), DeathMove::None);
    }

    #[test]
    fn the_normal_scripted_loss_still_holds_the_guest() {
        // The Scion not beaten: held, with or without the story move.
        assert!(guest_held(true, false, true, true));
        assert!(guest_held(true, false, false, true));
        // Outside a scripted-loss map: as today.
        assert!(guest_held(false, true, true, true));
        // The host's side never changes here.
        assert!(guest_held(true, true, true, false));
    }

    #[test]
    fn a_guest_jump_after_a_win_is_not_held() {
        assert!(!guest_held(true, true, true, true));
        // Without its own story move (the game did not move it on): held as today.
        assert!(guest_held(true, true, false, true));
    }

    #[test]
    fn only_this_players_own_death_starts_the_mark() {
        // Dead: its own, anywhere.
        assert!(own_death_start(Some(0), false, false));
        assert!(own_death_start(Some(-5), true, false));
        // At the floor, nobody else dead, the world owner in a scripted-loss map: its own (test 8's host).
        assert!(own_death_start(Some(1), false, true));
        // At the floor with another player dead: that player's (signal (a) still covers the kick).
        assert!(!own_death_start(Some(1), true, true));
        // Above the floor: never (test 8's guest at full HP during the host's fall; a call right after a load).
        assert!(!own_death_start(Some(396), false, true));
        assert!(!own_death_start(Some(2), false, true));
        assert!(!own_death_start(None, false, true));
    }

    /// Review of spec 03 (finding 5): the floor counts only where it exists. A guest (or a player outside a scripted-loss
    /// map) at 1 HP while another player's death starts is not marked (its HostDead go-home stays skipped, its place
    /// stays "alive").
    #[test]
    fn a_living_player_at_one_hp_elsewhere_is_not_marked() {
        assert!(!own_death_start(Some(1), false, false));
        assert!(!own_death_start(Some(HP_FLOOR), false, false));
        // Its own real death still counts.
        assert!(own_death_start(Some(0), false, false));
    }

    /// Review of spec 03 (finding 2): test 8's G1 order. The host's fall made the guest's own event set the respawn
    /// point (and 10010030) at G 05:52:30.80; the event killed the guest at 05:52:33.25 (0 HP), with the host at 1 HP.
    /// The story came 2.45 s before the guest's own death: not its own move, so the death is held (build 22) and the
    /// host's "H|" releases it quietly. A guest's own jump (its death and its story move together) is not held.
    #[test]
    fn the_host_fall_kill_of_a_guest_is_held() {
        let t0 = std::time::Instant::now();
        let killed = t0 + Duration::from_millis(2450);
        let own = story_came_with_own_death(Some(t0), Some(killed));
        assert!(!own);
        assert!(guest_held(true, true, own, true));
        // Its own jump: HP 0 first, the story within a frame or two.
        let jump = story_came_with_own_death(Some(t0 + Duration::from_millis(16)), Some(t0));
        assert!(jump);
        assert!(!guest_held(true, true, jump, true));
        assert!(story_came_with_own_death(Some(t0), Some(t0 + STORY_LEAD)));
        // A held guest whose event ran much later (at the host's fall): not its own move either.
        assert!(!story_came_with_own_death(Some(t0 + Duration::from_secs(20)), Some(t0)));
        // Nothing seen: no move.
        assert!(!story_came_with_own_death(None, Some(t0)));
        assert!(!story_came_with_own_death(Some(t0), None));
    }

    #[test]
    fn calls_close_together_are_one_sequence() {
        assert!(new_sequence(None));
        assert!(!new_sequence(Some(Duration::from_millis(17))));
        assert!(!new_sequence(Some(SEQUENCE_GAP)));
        assert!(new_sequence(Some(SEQUENCE_GAP + Duration::from_millis(1))));
    }

    #[test]
    fn the_own_death_mark_holds_in_its_load_while_fresh() {
        assert!(own_death_pending(Some(3), 3, Some(Duration::from_secs(5))));
        // The next load clears it.
        assert!(!own_death_pending(Some(3), 4, Some(Duration::from_secs(1))));
        // None set (also before the first load).
        assert!(!own_death_pending(None, 0, Some(Duration::from_secs(1))));
        assert!(own_death_pending(Some(0), 0, Some(Duration::from_secs(1))));
        // Stale.
        assert!(!own_death_pending(Some(3), 3, Some(OWN_DEATH_FRESH + Duration::from_secs(1))));
        assert!(!own_death_pending(Some(3), 3, None));
    }

    #[test]
    fn the_story_move_is_set_by_a_change_in_this_load() {
        // Test 8's host: 0 at the load, 10012020 at the Chapel grace, 18002020 at the fall.
        assert!(story_set(18_002_020, 0, 18_002_020));
        assert!(!story_set(10_012_020, 0, 18_002_020));
        // Already the post-loss grace at the load (a revisit after resting there): not this load's move.
        assert!(!story_set(18_002_020, 18_002_020, 18_002_020));
        // No grace charted for the map.
        assert!(!story_set(0, 5, 0));
    }

    #[test]
    fn the_charted_sites_read_as_calls_of_the_wrapper() {
        // 2.7.2.0's bytes: E8 73 D7 FE FF before 0x1405A8CDD, E8 83 D0 FE FF before 0x1405A93CD.
        let base = 0x1_4000_0000usize;
        assert!(site_calls_go_home(0xE8, base + 0x5A_8CDD, 0xFFFE_D773u32 as i32, base + GO_HOME_WRAPPER_RVA));
        assert!(site_calls_go_home(0xE8, base + 0x5A_93CD, 0xFFFE_D083u32 as i32, base + GO_HOME_WRAPPER_RVA));
        assert!(!site_calls_go_home(0xE9, base + 0x5A_93CD, 0xFFFE_D083u32 as i32, base + GO_HOME_WRAPPER_RVA));
        assert!(!site_calls_go_home(0xE8, base + 0x5A_93CD, 0, base + GO_HOME_WRAPPER_RVA));
    }

    #[test]
    fn the_watchdog_fires_once_after_ten_unheld_seconds() {
        assert!(stuck_due(STUCK_AFTER, false, false, false, false));
        assert!(!stuck_due(STUCK_AFTER - Duration::from_millis(1), false, false, false, false));
        assert!(!stuck_due(STUCK_AFTER, true, false, false, false));
        assert!(!stuck_due(STUCK_AFTER, false, true, false, false));
        assert!(!stuck_due(STUCK_AFTER, false, false, true, false));
    }

    /// Spec 2026-12-07c/05 decision 8: with every other player down the stuck line waits 20 s (G4's guest went home
    /// through "everyone is down" 10.6 s after its death).
    #[test]
    fn the_watchdog_waits_20_s_when_everyone_is_down() {
        assert!(!stuck_due(STUCK_AFTER, false, false, false, true));
        assert!(!stuck_due(Duration::from_millis(10_600), false, false, false, true));
        assert!(!stuck_due(STUCK_AFTER_ALL_DOWN - Duration::from_millis(1), false, false, false, true));
        assert!(stuck_due(STUCK_AFTER_ALL_DOWN, false, false, false, true));
        assert!(!stuck_due(STUCK_AFTER_ALL_DOWN, false, false, true, true), "once per death");
        assert!(!stuck_due(STUCK_AFTER_ALL_DOWN, true, false, false, true), "a load ends it");
    }

    /// Cross review: a stray HP-floor mark (the host at 1 HP in the Scion's normal loss, marked by the first step's
    /// calls for the guest's death) never sends the host's place as dead; the real death restart does once its
    /// go-home ran in this load; the switch off is build 22 (always alive).
    #[test]
    fn a_bare_floor_mark_does_not_send_the_place_as_dead() {
        assert!(!place_says_dead(true, true, false), "the normal scripted loss: marked, no restart ran");
        assert!(place_says_dead(true, true, true), "the host's fall: its restart's go-home ran");
        assert!(!place_says_dead(true, false, true), "the mark expired or a new load");
        assert!(!place_says_dead(false, true, true), "death_restart_runs off: build 22");
    }
}
