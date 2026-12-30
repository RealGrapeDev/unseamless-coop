//! Surfaces session actions the user requested from the overlay menu.
//!
//! The overlay (Present thread) enqueues a [`SessionAction`](unseamless_core::protocol::SessionAction)
//! when a menu row is activated; this feature drains the queue ([`crate::actionq`]) each frame on the
//! game thread and routes it. The lobby-lifecycle verbs (Open World / Join world / Leave world) drive
//! the co-op side-channel + lobby discovery ([`crate::coop`]); the host-only in-world toggles
//! (lock/PvP/…) are still the rig-gated apply layer ahead (rung 3) and toast a placeholder for now.
//!
//! The overlay only enqueues an action when its menu row is *enabled* (gated on Steam-readiness +
//! in-game + session state via [`unseamless_core::menu::SessionContext`]), so this layer trusts the
//! gating and doesn't re-check it.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use eldenring::cs::{CSSessionManager, LobbyState};
use unseamless_core::notifications::{DEFAULT_TOAST_SECS, Severity};
use unseamless_core::protocol::SessionAction;

use crate::feature::{Feature, Tick};
use crate::session_flow::Role;
use crate::session_probe::{LOBBY_CLIENT, LOBBY_HOST, LOBBY_ON_LEAVE, LOBBY_TRY_CREATE, LOBBY_TRY_JOIN};

#[derive(Default)]
pub struct SessionActionsTick {
    /// The leave key was down last frame (act on the press, not while held).
    leave_key_down: bool,
}

impl SessionActionsTick {
    pub fn new() -> Self {
        Self::default()
    }

    /// Every co-op module's per-frame work (game thread). Each tick is timed (spec 2026-12-05b/06 item 4: the host's
    /// 1.1 s frame at the guest's connect): one over 50 ms is named in the log ([`timed`]).
    fn module_ticks() {
        // Solo-like rules that switch with the session (no-op unless gameplay.solo_rules installed them).
        timed("solo_rules", crate::solo_rules::tick);
        // Shared progress from the other games (no-op unless flag_sync installed).
        timed("flag_sync", crate::flag_sync::tick);
        // The partner's movement meter (log only).
        timed("partner_motion", crate::partner_motion::tick);
        // The host's "<name> has joined" message.
        timed("coop_messages", crate::coop_messages::tick);
        // A build mismatch notice waiting for the game's message line.
        timed("build_info", crate::build_info::tick);
        // Travel together: report trips, and the partner's follow prompt.
        timed("travel", crate::travel::tick);
        // A member whose character went missing in this game's reload is built again.
        timed("rebuild_players", crate::rebuild_players::tick);
        // Cutscene logs and the black-screen rescue.
        timed("cutscene_watch", crate::cutscene_watch::tick);
        // A boss intro by its walker: the host's hold and skip, the guest's phases (docs/plans/2026-12-08/04).
        timed("boss_intro", crate::boss_intro::tick);
        // Packets per player, Steam's link state, frame stalls (log only).
        timed("net_watch", crate::net_watch::tick);
        // Every session message by type (summary; each one while a load is near).
        timed("net_trace", crate::net_trace::tick);
        // The going-home button lock goes when this game stays (docs/plans/2026-12-28/02).
        timed("leave_lock", crate::leave_lock::tick);
        // A boss clear keeps the session: its 1 s samples for 30 s after a boss defeat (log only).
        timed("boss_clear", crate::boss_clear::tick);
        // Rune count changes (log; shared runes build on it).
        timed("runes", crate::runes::tick);
        // Endings and the next journey: the host's held request, the guest's follow at home.
        timed("ending", crate::ending::tick);
        // Unique treasures and event rewards: the other players' copies, the ledger seed.
        timed("items_both", crate::items_both::tick);
        // The host's graces on a guest's map.
        timed("grace_map", crate::grace_map::tick);
        // The session's state for the player: goodbyes, the view, the sentences (right before the items, whose
        // use reads the view).
        timed("session_flow", crate::session_flow::tick);
        // The session items: stamped rows, the give, and a use waiting to run.
        timed("session_items", crate::session_items::tick);
        // The guest's door, lever and other "Open" prompts the game hides in another player's world (spec
        // 2026-12-05b/02).
        timed("guest_objacts", crate::guest_objacts::tick);
        // Boss fights: hold a dead player as a spectator, release on the boss's death / a rest.
        timed("boss_rules", crate::boss_rules::tick);
        // While another player is dead: this player's HUD gauges for its spectator.
        timed("spectate_hud", crate::spectate_hud::tick);
        timed("respawn_target", crate::respawn_target::tick);
        // What moves the host moves the guest: moves without a load (cutscenes), a held death following a trip.
        timed("follow_host", crate::follow_host::tick);
        // A guest's last grace (log, and the fix after its rest).
        timed("grace_watch", crate::grace_watch::tick);
        // The guest's load after a summon (timing logs, the texture cap, the sync nudge).
        timed("join_speed", crate::join_speed::tick);
        // Another player's character left hidden after a load is shown (once, at the right moment).
        timed("show_players", crate::show_players::tick);
        // A player who died and came back in the session is drawn again (its copy's death fade undone in place).
        timed("revive_players", crate::revive_players::tick);
        // Another player's Torrent (log; the summon behind a switch).
        timed("horse_watch", crate::horse_watch::tick);
        // The in-place join's blocks and rest (instant_join.rs).
        timed("instant_join", crate::instant_join::tick);
        // Log-only probes: the multiplayer-only walls, the door finder's inputs and uses per load, the script doors'
        // epoch summaries (docs/plans/2026-12-05/02-wall-and-door-probes.md).
        timed("wall_watch", crate::wall_watch::tick);
        timed("objact_watch", crate::objact_watch::tick);
        timed("door_watch", crate::door_watch::tick);
        // The character names this game knows, masked in what leaves the PC (spec 2026-12-07b/04 item 4).
        timed("privacy", crate::privacy::tick);
        // A guest inside a started boss fight is marked as in it, and so are the copies (docs/plans/2026-12-28/06).
        timed("fight_mark", crate::fight_mark::tick);
        // Who each boss fights (probe), the dead host's boss turned back to the living (docs/plans/2026-12-07c/04).
        timed("boss_watch", crate::boss_watch::tick);
        // The item dialog and the popup menu after an award (log only, live switch `item_dialog_watch`).
        timed("item_popup", crate::item_popup::tick);
        // Melina at a grace on both screens: received SHOW / HIDE, relays, heartbeats (spec 2026-12-07c/07).
        timed("melina_mirror", crate::melina_mirror::tick);
        // A guest's temporary map flags end with their map (docs/plans/2026-12-28/03); before world_mirror asks.
        timed("temp_life", crate::temp_life::tick);
        // The host's NPC spot flags and quest blocks in a guest's view of its world (spec 2026-12-07c/08).
        timed("world_mirror", crate::world_mirror::tick);
        // Gold summon signs: the host's verdicts and answers, the guest's asks, requests and field-sign copies (spec
        // 2026-12-07c/10).
        timed("sign_watch", crate::sign_watch::tick);
        // Spec 2026-12-07/01: the combat probes (log only; live switch `combat_watch`).
        timed("combat_watch", crate::combat_watch::tick);
        // Each game's combat hello: what it can do, and whether fast enemy sync and parry claims run (log only by
        // itself; docs/plans/2026-12-07/02-combat-capabilities.md).
        timed("combat_caps", crate::combat_caps::tick);
        // Fast enemy sync: whether this game's 0x04 sender is answered "due" every frame, and its 5 s line
        // (docs/plans/2026-12-07/03-fast-enemy-sync.md).
        timed("enemy_sync", crate::enemy_sync::tick);
        // Parry claim logging: every claim sent, received, answered, and the owner's record for the lead (log only;
        // docs/plans/2026-12-07/04-parry-claims-dry-run.md).
        timed("claim_watch", crate::claim_watch::tick);
        // One parry verdict: the copy snapshot the slot-9 hook reads, the copy-parry lines, the session's breaker reset
        // (docs/plans/2026-12-08/05-one-parry-verdict.md).
        timed("parry_sole", crate::parry_sole::tick);
        // The game's own banners for the other players: a partner's grace near here, a boss another player killed
        // (docs/plans/2026-12-08/09-the-games-own-banners.md).
        timed("game_banner", crate::game_banner::tick);
    }
}

/// Run one module's per-frame tick; with `net_watch` on, a tick over 50 ms is named (`net: {module} took {ms} ms on the
/// game thread`; net_watch::step_took, capped). Two clock reads per tick; nothing else.
fn timed(module: &'static str, tick: fn()) {
    if !crate::solo_rules::live_net_watch() {
        tick();
        return;
    }
    let started = Instant::now();
    tick();
    crate::net_watch::game_step_took(module, started);
}

/// Whether this process owns the foreground window (two games run on one PC on the test rig, and
/// `GetAsyncKeyState` is global: only the game in front may act on a key).
pub(crate) fn this_game_in_front() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    // SAFETY: plain Win32 queries with no pointers kept; `pid` is a local out-parameter.
    unsafe {
        let window = GetForegroundWindow();
        if window.0.is_null() {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(window, Some(&mut pid));
        pid == std::process::id()
    }
}

/// The frame count of this feature's last tick (a held leave says how many frames it waited).
static FRAME: AtomicU64 = AtomicU64::new(0);
/// A leave asked for while the game's own create or join was still in flight (lobby TryToCreateSession /
/// TryToJoinSession): when, on which frame, and whether the session it waited for was already read up on a
/// frame before. `leave_session` (`0x140CB1560`) only sets its deferred byte there, and stay_connected's site B
/// drops that byte, so the request would be lost. Only the game call is held: the role's bookkeeping and the
/// side channel's leave ran when it was asked for.
static LEAVE_HELD: Mutex<Option<(Instant, u64, bool)>> = Mutex::new(None);
/// A held leave older than this is dropped (a create or join that never got anywhere).
const LEAVE_HELD_MAX: Duration = Duration::from_secs(45);

/// A new request (Open World, a join) drops a leave still held.
pub(crate) fn clear_held_leave() {
    if LEAVE_HELD.lock().unwrap_or_else(|e| e.into_inner()).take().is_some() {
        log::info!("held leave dropped: a new request");
    }
}

/// The live session manager and its lobby state.
fn manager_and_lobby() -> Option<(usize, LobbyState)> {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| {
        (s as *const CSSessionManager as usize, crate::session::read(s).lobby_state)
    })
}

/// Call the game's `leave_session` on the live manager (lobby Host or Client): the leave is noted as the
/// mod's own, let through stay_connected's gate once, and logged. Game thread.
fn call_leave_session(manager: usize, lobby: LobbyState) -> bool {
    crate::session_probe::note_mod_leave();
    crate::stay_connected::allow_next_leave();
    log::info!("leave-session key: leaving the co-op session (lobby state {lobby:?})");
    let base = match unsafe { windows::Win32::System::LibraryLoader::GetModuleHandleA(windows::core::PCSTR::null()) } {
        Ok(h) => h.0 as usize,
        Err(e) => {
            log::error!("leave-session key: GetModuleHandle(NULL) failed: {e}");
            return false;
        }
    };
    type LeaveSession = unsafe extern "system" fn(usize);
    // SAFETY: `leave_session` (`0x140cb1560`, its entry byte-checked at boot before any hook was placed on it:
    // `stay_connected::check_leave_entry`, tested by every caller) takes the CSSessionManager; this runs on the
    // game thread (feature tick), where the game calls it too.
    let leave: LeaveSession =
        unsafe { std::mem::transmute::<usize, LeaveSession>(base + crate::stay_connected::LEAVE_SESSION_OFFSET) };
    unsafe { leave(manager) };
    true
}

/// What [`leave_game_session`] did.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum GameLeave {
    /// `leave_session` was called.
    Called,
    /// A create or join is in flight: the call waits for it ([`LEAVE_HELD`]).
    Held,
    /// The game is already leaving.
    Leaving,
    NoSession,
    /// The leave entry does not read as expected: never called.
    Refused,
}

/// What a leave does to the game session in lobby state `lobby` (its `u32`).
fn game_leave_for(lobby: u32) -> GameLeave {
    match lobby {
        LOBBY_HOST | LOBBY_CLIENT => GameLeave::Called,
        LOBBY_TRY_CREATE | LOBBY_TRY_JOIN => GameLeave::Held,
        LOBBY_ON_LEAVE => GameLeave::Leaving,
        _ => GameLeave::NoSession,
    }
}

/// End this game's session the game's own way, or hold the call while a create / join is in flight.
fn leave_game_session() -> GameLeave {
    if !crate::stay_connected::leave_entry_ok() {
        log::warn!("leave: refused — the leave entry does not read as expected");
        crate::session_flow::leave_refused();
        return GameLeave::Refused;
    }
    let Some((manager, lobby)) = manager_and_lobby() else {
        log::warn!("leave-session key: no session manager yet");
        return GameLeave::NoSession;
    };
    let what = game_leave_for(lobby as u32);
    match what {
        GameLeave::Called => {
            call_leave_session(manager, lobby);
        }
        GameLeave::Held => {
            *LEAVE_HELD.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), FRAME.load(Ordering::Relaxed), false));
            log::info!("leave held: lobby {lobby:?}");
        }
        _ => {}
    }
    what
}

/// What becomes of a held leave in lobby state `lobby` (its `u32`) at age `age`; `seen_up`: a frame before
/// already read the session up.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Held {
    Issue,
    /// The first frame that reads the session up: the leave waits one more frame.
    Seen,
    Keep,
    Drop,
}

/// The game's `leave_session` writes lobby OnLeave at once for Host / Client (its entry bytes, 2.7.2.0), and
/// this runs before everything else of the mod. Issued on the first frame that reads the session, the session
/// was never seen by the join driver (no Client session counted, the join logged as a failed attempt, none of
/// the gates of a later join), by `session_flow::tick_facts` (no end, no "Returning") nor by the views. So that
/// first frame only marks the leave, every module reads the session once, and the next frame issues it: the
/// same as a leave asked for one frame after the session came up.
fn held_leave_for(lobby: u32, age: Duration, seen_up: bool) -> Held {
    match lobby {
        LOBBY_HOST | LOBBY_CLIENT if seen_up => Held::Issue,
        LOBBY_HOST | LOBBY_CLIENT => Held::Seen,
        LOBBY_TRY_CREATE | LOBBY_TRY_JOIN if age < LEAVE_HELD_MAX => Held::Keep,
        _ => Held::Drop,
    }
}

/// First thing each frame: a held leave is issued on the frame after the session it waited for was first read
/// up, or dropped.
fn held_leave_tick() {
    let Some((at, frame, seen_up)) = *LEAVE_HELD.lock().unwrap_or_else(|e| e.into_inner()) else { return };
    let Some((manager, lobby)) = manager_and_lobby() else { return };
    let what = held_leave_for(lobby as u32, at.elapsed(), seen_up);
    if what == Held::Keep {
        return;
    }
    if what == Held::Seen {
        *LEAVE_HELD.lock().unwrap_or_else(|e| e.into_inner()) = Some((at, frame, true));
        return;
    }
    *LEAVE_HELD.lock().unwrap_or_else(|e| e.into_inner()) = None;
    if what == Held::Issue {
        log::info!("held leave issued after {} frame(s)", FRAME.load(Ordering::Relaxed).saturating_sub(frame));
        if crate::stay_connected::leave_entry_ok() {
            call_leave_session(manager, lobby);
        }
    } else {
        log::info!("held leave dropped: lobby {lobby:?}");
    }
}

/// Fork (2026-12-01): leave the co-op session on purpose (`gameplay.leave_session_key`). Lets the
/// game's own `leave_session` through stay_connected's gate once, calls it on the live session manager
/// (game thread), and drops the mod's side channel so the join driver does not join again; the game
/// then lets "Quit Game" be used without Alt+F4.
///
/// 2026-12-04 (live switch `session_repeat`; docs/plans/2026-12-04/01-session-reopen-and-items.md): `why` is
/// who asked ("F10", "item", "ending", "host alone"). A host's leave closes its world (not "host alone": that
/// one only ends the game session and keeps the side channel and its lobby); a guest's cancels its join
/// request. The game call is held while a create or join is in flight; the partner is told why through the
/// side channel's goodbye. With the switch off this is the body of before.
///
/// The leave key closes the world only while the flow is active ([`leave_closes_world`]): the key that opens a
/// closed world again and every sentence that says "closed" belong to the flow.
pub(crate) fn leave_session_now(why: &'static str) {
    if !crate::solo_rules::live(crate::solo_rules::Live::SessionRepeat) {
        leave_session_once();
        return;
    }
    let role = crate::session_flow::role();
    let lobby = manager_and_lobby().map_or("no session manager".to_string(), |(_, lobby)| format!("{lobby:?}"));
    log::info!("leave: {why} (role {}, lobby {lobby})", role.name());
    let host_alone = why == "host alone";
    match role {
        Role::Host => {
            if leave_closes_world(why, crate::session_flow::active()) {
                crate::session_flow::close_world(why);
            }
        }
        Role::Guest | Role::None => {
            crate::session_probe::cancel_join();
            // (Read only by the join driver's body of before.)
            crate::session_probe::stop_joining();
            crate::session_flow::note_own_leave();
        }
    }
    // The steps before and after run whatever this one answers.
    let _ = leave_game_session();
    if !host_alone {
        let code = if role == Role::Host { crate::session_flow::BYE_HOST_CLOSED } else { crate::session_flow::BYE_LEFT };
        crate::coop::leave_with(code, crate::flag_sync::own_name());
    }
}

/// Whether a host's leave asked for by `why` closes its world (nothing then opens it again but Open World / the
/// connect key or a game restart). "host alone" never does: it only ends the game session. The item and an
/// ending always do. The leave key does while the flow is active (`flow_active` =
/// `session_flow::active()`), where the connect key opens the world again and the message line says "closed".
/// With the flow switched off the key that would open it does nothing on a host and nothing is said, so the
/// leave key acts as it did before: the session ends and `auto_session` opens the world again by itself.
fn leave_closes_world(why: &str, flow_active: bool) -> bool {
    match why {
        "host alone" => false,
        "F10" => flow_active,
        _ => true,
    }
}

/// [`leave_session_now`] as it was before `session_repeat` (plus the boot check of the leave entry).
fn leave_session_once() {
    let Some((manager, lobby)) = manager_and_lobby() else {
        log::warn!("leave-session key: no session manager yet");
        return;
    };
    if !crate::stay_connected::leave_entry_ok() {
        log::warn!("leave: refused — the leave entry does not read as expected");
        crate::session_flow::leave_refused();
        return;
    }
    crate::session_probe::stop_joining();
    if !call_leave_session(manager, lobby) {
        return;
    }
    crate::coop::leave();
    crate::notify::with_mut(|n| n.toast(Severity::Info, "Left the co-op session".to_string(), DEFAULT_TOAST_SECS));
}

impl Feature for SessionActionsTick {
    fn name(&self) -> &'static str {
        "session-actions"
    }

    // Default phase (`FrameBegin`): runs every frame, including at menus/title where the overlay is
    // usable. Registered after `notifications` (the ager), so toasts it pushes age from next frame.

    fn on_frame(&mut self, tick: Tick) {
        FRAME.store(tick.frame, Ordering::Relaxed);
        // The OS query budget's frame starts here, before any module asks (spec 2026-12-07c/11 decision 3).
        crate::door_watch::frame_begin();
        // A leave that waited for a create or join in flight.
        held_leave_tick();
        // The moment this game finished loading (read by the modules below).
        crate::world_load::tick();
        // The rejoin probe's per-frame part (`rejoin_watch`, log only): G and the last load for the veto hook.
        crate::session_probe::rejoin_tick();
        // The roster size and the moment a session ended (modules or not: SDK reads only).
        crate::session_flow::tick_facts();
        // The co-op modules below exist only when gameplay.solo_rules installed them.
        if crate::solo_rules::modules_installed() {
            Self::module_ticks();
        }
        // Pad button pictures: its own hooks, placed whether or not the co-op modules were.
        crate::pad_glyphs::tick();
        // The leave key: act once per press, only in the game window in front.
        let key = crate::state::with(|c| unseamless_core::config::function_key_code(&c.gameplay.leave_session_key));
        if let Some(vk) = key {
            // SAFETY: a plain Win32 key-state query.
            let down = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(vk as i32) } as u16
                & 0x8000
                != 0;
            if down && !self.leave_key_down && this_game_in_front() {
                leave_session_now("F10");
            }
            self.leave_key_down = down;
        }
        for action in crate::actionq::drain() {
            log::info!("menu requested session action {action:?}");
            match action {
                // Lobby lifecycle: start hosting / joining (reading the live config for the password),
                // or tear the session down. The co-op driver owns the progress banners + result toasts.
                SessionAction::OpenWorld => crate::coop::host(&crate::state::snapshot()),
                SessionAction::JoinWorld => crate::coop::join(&crate::state::snapshot()),
                SessionAction::LeaveWorld => crate::coop::leave(),
                // In-world toggles (host-only) are the rung-3 apply layer still ahead.
                SessionAction::LockWorld
                | SessionAction::UnlockWorld
                | SessionAction::TogglePvp
                | SessionAction::TogglePvpTeams
                | SessionAction::ToggleFriendlyFire => {
                    crate::notify::with_mut(|n| {
                        n.toast(
                            Severity::Info,
                            format!("{} (not wired up yet)", action.label()),
                            DEFAULT_TOAST_SECS,
                        )
                    });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_probe::{LOBBY_FAILED_CREATE, LOBBY_FAILED_JOIN, LOBBY_NONE};

    #[test]
    fn a_leave_is_called_held_or_not_needed_by_lobby_state() {
        assert_eq!(game_leave_for(LOBBY_HOST), GameLeave::Called);
        assert_eq!(game_leave_for(LOBBY_CLIENT), GameLeave::Called);
        // A create or join in flight: the game's own leave would only set a byte that is dropped.
        assert_eq!(game_leave_for(LOBBY_TRY_CREATE), GameLeave::Held);
        assert_eq!(game_leave_for(LOBBY_TRY_JOIN), GameLeave::Held);
        assert_eq!(game_leave_for(LOBBY_ON_LEAVE), GameLeave::Leaving);
        for lobby in [LOBBY_NONE, LOBBY_FAILED_CREATE, LOBBY_FAILED_JOIN] {
            assert_eq!(game_leave_for(lobby), GameLeave::NoSession);
        }
    }

    #[test]
    fn the_leave_key_closes_the_world_only_with_the_flow() {
        // The flow is active: the leave key is the host item's Close World.
        assert!(leave_closes_world("F10", true));
        // The flow is switched off (session_repeat still on): the connect key does not open a closed world
        // there and nothing says "closed", so the key only ends the session, as before; auto_session hosts again.
        assert!(!leave_closes_world("F10", false));
        // The item and an ending close in either case; "host alone" never does (the world stays open).
        for flow in [true, false] {
            assert!(leave_closes_world("item", flow));
            assert!(leave_closes_world("ending", flow));
            assert!(!leave_closes_world("host alone", flow));
        }
    }

    #[test]
    fn a_held_leave_is_issued_in_the_session_and_dropped_without_one() {
        let young = Duration::from_secs(1);
        // The session it waited for is up. The first frame that reads it only marks the leave (the join driver,
        // the session's facts and the views read the session once); the frame after issues it, however old.
        assert_eq!(held_leave_for(LOBBY_HOST, young, false), Held::Seen);
        assert_eq!(held_leave_for(LOBBY_CLIENT, Duration::from_secs(60), false), Held::Seen);
        assert_eq!(held_leave_for(LOBBY_HOST, young, true), Held::Issue);
        assert_eq!(held_leave_for(LOBBY_CLIENT, Duration::from_secs(60), true), Held::Issue);
        // Still in flight: kept, up to 45 s.
        assert_eq!(held_leave_for(LOBBY_TRY_JOIN, young, false), Held::Keep);
        assert_eq!(held_leave_for(LOBBY_TRY_CREATE, Duration::from_secs(44), false), Held::Keep);
        assert_eq!(held_leave_for(LOBBY_TRY_JOIN, Duration::from_secs(45), false), Held::Drop);
        // The attempt ended without a session, or the game is leaving by itself: nothing left to leave, also
        // when the session was up for the one marked frame and is gone on the next.
        for lobby in [LOBBY_NONE, LOBBY_FAILED_CREATE, LOBBY_FAILED_JOIN, LOBBY_ON_LEAVE] {
            for seen_up in [false, true] {
                assert_eq!(held_leave_for(lobby, young, seen_up), Held::Drop);
            }
        }
    }
}
