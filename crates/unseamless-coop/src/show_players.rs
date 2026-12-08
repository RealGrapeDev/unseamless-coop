//! Fork (2026-12-02): another player's character is never left invisible. Owner: "Could you check if there
//! are any other moments in the game this could happen" (an invisible character after a load).
//!
//! Static analysis of 2.7.2.0 (read-only): the remote-player creator `0x140B091A0` (`0x140B09282`) clears a
//! co-op phantom's draw flag (ChrIns+0x1C5 bit 3, chr types 1 / 17 / 19 and the +0xA group); it is shown
//! again only by event 4069 OnEnableDraw (handler `0x14059D220`), which the arriving player's OWN game
//! raises once per load (STEP_HorseWait -> InGameStart `0x14059A690` -> SummonMotion_wait `0x1405A1540`).
//! In-area warps (ladders, coffins, lifts) send packet 0x60 (`0x140CA3DB0`): 1 hides the sender and puts it
//! in the session's fade list with a timer, 0 or the timer shows it again (`0x140CBC8B0`). So a character
//! this game creates after its player's 4069 (a rebuild, a world reset, a late join, a creation mid-warp)
//! stays invisible.
//!
//! The moments here (no per-frame writes):
//! - each game tells the others the moment it finished a load in a session (`Progress` [`KIND_LOADED`];
//!   `world_load`) — its player is in the world;
//! - a character of a player whose game said so, hidden on this game and not in the in-area warp fade
//!   list, is shown once, when it is created (or when that word arrives, whichever is later), and its
//!   spawn invincibility (bit 4, cleared by event 4064 normally) cleared with it.
//!
//! Live switch `show_players`.
//!
//! 2026-12-05 (docs/plans/2026-12-05/02-wall-and-door-probes.md, "Lining the two games up"): each game counts its own
//! loads (`world_load::seq`), so the probe lines carry `L{seq}`, the "finished loading" word carries this game's load
//! number (older builds ignore it), and two `probe sync` lines a load (no switch) pair the two logs' numbers.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

use eldenring::cs::{CSSessionManager, LobbyState, PlayerIns, WorldChrMan};
use fromsoftware_shared::Subclass;

/// `Progress` kind: "this game finished loading and its player is in the world".
pub const KIND_LOADED: u8 = 18;

static REPORTED_LOAD: AtomicU32 = AtomicU32::new(0);
/// The load whose end the `probe sync` line has named.
static SYNC_LOAD: AtomicU32 = AtomicU32::new(0);
/// When `boss_rules::in_session_now()` last turned true on this game ("into the session" in the sync lines).
static SESSION_SINCE: Mutex<Option<std::time::Instant>> = Mutex::new(None);

/// Seconds since this game's session began (0 when not in one).
fn session_seconds() -> f32 {
    SESSION_SINCE.try_lock().ok().and_then(|s| s.map(|t| t.elapsed().as_secs_f32())).unwrap_or(0.0)
}

/// The partner's load number as a sync line prints it (pure): `L?` for an older build's 0.
fn partner_load_text(id: u32) -> String {
    if id == 0 { "L?".to_string() } else { format!("L{id}") }
}

#[derive(Default)]
struct State {
    /// Players whose game said it finished a load (by Steam id).
    in_world: HashSet<u64>,
    /// Characters already shown (address -> Steam id), so each creation is handled once.
    shown: HashMap<usize, u64>,
    /// Each player's last "finished loading" word: when it came and that game's load number (revive_players).
    loaded: HashMap<u64, (std::time::Instant, u32)>,
}
static STATE: Mutex<Option<State>> = Mutex::new(None);

fn session() -> Option<(LobbyState, u32)> {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| {
        (crate::session::read(s).lobby_state, {
            let addr = s as *const CSSessionManager as usize;
            // SAFETY: the live session manager's protocol word.
            unsafe { ((addr + 0x10) as *const u32).read_volatile() }
        })
    })
}

/// From flag_sync's receiver: `from`'s game finished a load (`load`: its own load number; 0 from an older build).
pub fn on_loaded(from: u64, load: u32) {
    log::info!("probe sync: L{} here; the partner finished its load {}", crate::world_load::seq(), partner_load_text(load));
    // If this game's player is riding, its mount is sent again so that game shows the horse (horse_watch).
    crate::horse_watch::resend_mount_soon();
    // The host's lit graces for the guest's map (grace_map).
    crate::grace_map::send_to_guests();
    crate::net_trace::detail_for(20, "another game finished loading");
    // Torrent (static analysis): a mount is sent once, when it starts (type-3 packet, ride node vtable
    // +0x48); a game that loads in later never gets it and shows the rider without a horse. Before a
    // re-send is built, log this game's ride state at this moment (ChrIns+0x190 -> +0xE8 -> +0x10 -> +0x50).
    let ride = crate::sdk::with_active_main_player(|p| {
        let chr = p as *mut PlayerIns as usize;
        let peek = |a: usize| if a < 0x10000 { 0 } else { unsafe { (a as *const usize).read_volatile() } };
        let node = peek(peek(peek(chr + 0x190) + 0xe8) + 0x10);
        // SAFETY: a read of the ride node's state word (null-checked chain above).
        let state = if node < 0x10000 { -1 } else { unsafe { ((node + 0x50) as *const i32).read_volatile() } };
        (node, state)
    });
    log::info!("show_players: another game finished loading; this player's ride node {:#x}, state {:?}", ride.map_or(0, |r| r.0), ride.map(|r| r.1));
    if let Ok(mut g) = STATE.lock() {
        let state = g.get_or_insert_with(State::default);
        state.in_world.insert(from);
        state.loaded.insert(from, (std::time::Instant::now(), load));
    }
}

/// When `steam_id`'s game last said it finished a load in this session, and its load number (0 from an older build).
/// docs/plans/2026-12-06/02-revive-remote-players.md: a dead player's copy is revived only after such a word.
pub fn last_loaded(steam_id: u64) -> Option<(std::time::Instant, u32)> {
    STATE.try_lock().ok().and_then(|g| g.as_ref().and_then(|s| s.loaded.get(&steam_id).copied()))
}

/// Forget that the character at `chr` was shown, so the next frame handles it again like a new creation (its draw flag
/// and spawn invincibility, unless its player is mid in-area warp). revive_players calls it after it undid the copy's
/// death fade (docs/plans/2026-12-06/02-revive-remote-players.md).
pub fn forget(chr: usize) {
    if let Ok(mut g) = STATE.lock()
        && let Some(state) = g.as_mut()
    {
        state.shown.remove(&chr);
    }
}

/// What the unread guard's re-arm did (docs/plans/2026-12-07b/02-boss-clear-keeps-session.md).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rearm {
    /// No copy of that player in this game.
    NoCopy,
    /// Nothing done: the `show_players` switch is off.
    ShowPlayersOff,
    /// Nothing done: that player's game has not said it finished loading (its copy is shown on that word).
    NotInWorld,
    /// Forgotten (handled again next frame as a new creation); it was drawn.
    Drawn,
    /// Forgotten; its draw flag is set but its tint alpha +0x240 is 0 (a fade like the boss clear's departure,
    /// `BlockClear_LeaveAction2`): the re-arm does not undo a fade.
    Faded,
    /// Forgotten; mid in-area warp, so its own fade shows it.
    Warping,
    /// Forgotten and its draw flag set now.
    Shown,
}

/// The step of a re-arm (pure): show_players' own rules first (its switch, the player's "finished loading" word), then
/// the copy's state (`hidden`: draw flag off; `faded`: tint alpha +0x240 at 0; `warping`: in the in-area fade list).
fn rearm_step(found: bool, show_on: bool, in_world: bool, hidden: bool, faded: bool, warping: bool) -> Rearm {
    match (found, show_on, in_world, hidden) {
        (false, ..) => Rearm::NoCopy,
        (true, false, ..) => Rearm::ShowPlayersOff,
        (true, true, false, _) => Rearm::NotInWorld,
        (true, true, true, false) if faded => Rearm::Faded,
        (true, true, true, false) => Rearm::Drawn,
        (true, true, true, true) if warping => Rearm::Warping,
        (true, true, true, true) => Rearm::Shown,
    }
}

/// The unread guard's re-arm of `steam_id`'s copy (game thread), under show_players' own rules (its switch on, the
/// player's game in the world): [`forget`] and the draw-flag step at once (the draw flag only; the spawn invincibility
/// of a new creation is left as it is). A copy faded out by a departure event keeps its fade (`Rearm::Faded`). Returns
/// the copy's address (0: none) and the step.
pub(crate) fn rearm(steam_id: u64) -> (usize, Rearm) {
    let found = others().into_iter().find(|(_, id, _)| *id == steam_id);
    let (addr, hidden) = found.map_or((0, false), |(a, _, h)| (a, h));
    let in_world = STATE.lock().ok().is_some_and(|g| g.as_ref().is_some_and(|s| s.in_world.contains(&steam_id)));
    let faded = found.is_some() && crate::patch::field::<f32>(addr, 0x240) <= 0.0;
    let warping = found.is_some() && hidden && fading_ids().contains(&steam_id);
    let step = rearm_step(found.is_some(), crate::solo_rules::live_show_players(), in_world, hidden, faded, warping);
    if matches!(step, Rearm::Drawn | Rearm::Faded | Rearm::Warping | Rearm::Shown) {
        forget(addr);
    }
    if step == Rearm::Shown {
        // SAFETY: a PlayerIns of this game's player set (found this frame), on the game thread; its own draw flag
        // (ChrIns+0x1C5 bit 3), as the frame step writes it.
        unsafe { (*(addr as *mut PlayerIns)).superclass_mut().chr_flags1c5.set_enable_render(true) };
    }
    (addr, step)
}

fn fading_ids() -> Vec<u64> {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| {
        if s.stay_in_multiplay_area_warp_data.as_ptr().is_null() {
            return Vec::new();
        }
        s.stay_in_multiplay_area_warp_data.player_fade_tracker.iter().map(|e| e.steam_id).collect()
    })
    .unwrap_or_default()
}

/// Other players' characters here: (address, Steam id, hidden). Empty with no `WorldChrMan` (a load).
fn others() -> Vec<(usize, u64, bool)> {
    crate::sdk::with_instance::<WorldChrMan, _>(|wcm| {
        let main = wcm.main_player.as_ref().map(|p| p.as_ptr() as usize);
        let set = &wcm.player_chr_set;
        let mut out = Vec::new();
        for i in 0..set.capacity as usize {
            // SAFETY: an index inside the set's entry array; a plain read of its pointer.
            let chr = unsafe { std::ptr::read(std::ptr::addr_of!((*set.entries.as_ptr().add(i)).chr_ins)) };
            let Some(chr) = chr else { continue };
            let addr = chr.as_ptr() as usize;
            if Some(addr) == main {
                continue;
            }
            // SAFETY: a PlayerIns of the set; its session entry pointer is null-checked.
            let (steam_id, hidden) = unsafe {
                let p: &PlayerIns = chr.as_ref();
                let entry = p.session_manager_player_entry.as_ptr();
                let id = if entry.is_null() { 0 } else { (*entry).steam_id };
                (id, !p.superclass().chr_flags1c5.enable_render())
            };
            if steam_id != 0 {
                out.push((addr, steam_id, hidden));
            }
        }
        out
    })
    .unwrap_or_default()
}

/// How many other players' characters are in this game right now (for net_watch's settled rule).
pub(crate) fn others_here() -> usize {
    others().len()
}

/// One other player's copy as the boss-clear samples and the unread guard's warning show it (log only).
#[derive(Debug, Clone, Copy)]
pub(crate) struct CopyView {
    pub addr: usize,
    pub steam_id: u64,
    pub hidden: bool,
    /// In the session's in-area warp fade list.
    pub fading: bool,
    /// The player set entry's load status and update type (raw bytes).
    pub load: u8,
    pub update: u8,
}

/// Every other player's copy here with its set entry's state (game thread; empty with no `WorldChrMan`).
pub(crate) fn copy_views() -> Vec<CopyView> {
    let fading = fading_ids();
    crate::sdk::with_instance::<WorldChrMan, _>(|wcm| {
        let main = wcm.main_player.as_ref().map(|p| p.as_ptr() as usize);
        let set = &wcm.player_chr_set;
        let mut out = Vec::new();
        for i in 0..set.capacity as usize {
            // SAFETY: an index inside the set's entry array; plain reads of its pointer and its two state bytes (read as
            // bytes, never as the SDK's enums).
            let (chr, load, update) = unsafe {
                let entry = set.entries.as_ptr().add(i);
                (
                    std::ptr::read(std::ptr::addr_of!((*entry).chr_ins)),
                    std::ptr::read(std::ptr::addr_of!((*entry).chr_load_status) as *const u8),
                    std::ptr::read(std::ptr::addr_of!((*entry).chr_update_type) as *const u8),
                )
            };
            let Some(chr) = chr else { continue };
            let addr = chr.as_ptr() as usize;
            if Some(addr) == main {
                continue;
            }
            // SAFETY: a PlayerIns of the set; its session entry pointer is null-checked.
            let (steam_id, hidden) = unsafe {
                let p: &PlayerIns = chr.as_ref();
                let entry = p.session_manager_player_entry.as_ptr();
                let id = if entry.is_null() { 0 } else { (*entry).steam_id };
                (id, !p.superclass().chr_flags1c5.enable_render())
            };
            if steam_id != 0 {
                out.push(CopyView { addr, steam_id, hidden, fading: fading.contains(&steam_id), load, update });
            }
        }
        out
    })
    .unwrap_or_default()
}

/// Every frame on the game thread (reads; writes only at the moments above).
pub fn tick() {
    let _ = std::panic::catch_unwind(frame);
}

fn frame() {
    let Some((lobby, protocol)) = session() else { return };
    let in_session = matches!(lobby, LobbyState::Host | LobbyState::Client);
    // The probes' clock and load line (no switch: two lines per load).
    if let Ok(mut since) = SESSION_SINCE.try_lock() {
        match (crate::boss_rules::in_session_now(), since.is_some()) {
            (true, false) => *since = Some(std::time::Instant::now()),
            (false, true) => *since = None,
            _ => {}
        }
    }
    let load = crate::world_load::seq();
    if in_session && protocol == 6 && SYNC_LOAD.swap(load, Ordering::Relaxed) != load {
        log::info!("probe sync: this game finished load L{load} ({:.1} s into the session)", session_seconds());
    }
    let Ok(mut guard) = STATE.lock() else { return };
    let state = guard.get_or_insert_with(State::default);
    if !in_session {
        state.in_world.clear();
        state.shown.clear();
        state.loaded.clear();
        return;
    }
    if !crate::solo_rules::live_show_players() {
        return;
    }
    // This game finished a load in the world: tell the others once, with this game's load number.
    if protocol == 6 && REPORTED_LOAD.swap(load, Ordering::Relaxed) != load {
        crate::progress::report(KIND_LOADED, load, crate::flag_sync::own_name());
    }
    // Other players' characters here: (address, Steam id, hidden).
    let others = others();
    // A shown character that is gone: its player is reloading; wait for its next "finished loading".
    let gone: Vec<u64> = state.shown.iter().filter(|(a, _)| !others.iter().any(|(o, _, _)| o == *a)).map(|(_, id)| *id).collect();
    for id in gone {
        state.in_world.remove(&id);
    }
    state.shown.retain(|addr, _| others.iter().any(|(a, _, _)| a == addr));
    let mut fading: Option<Vec<u64>> = None;
    for (addr, id, hidden) in others {
        if state.shown.contains_key(&addr) || !state.in_world.contains(&id) {
            continue;
        }
        state.shown.insert(addr, id);
        if !hidden {
            continue;
        }
        if fading.get_or_insert_with(fading_ids).contains(&id) {
            // Mid in-area warp: its own fade shows it; handle it again if it is still hidden later.
            state.shown.remove(&addr);
            continue;
        }
        // SAFETY: a PlayerIns of this game's player set (found this frame), on the game thread; its own
        // draw / spawn-invincibility flag byte (ChrIns+0x1C5).
        let flags = unsafe { &mut (*(addr as *mut PlayerIns)).superclass_mut().chr_flags1c5 };
        flags.set_enable_render(true);
        flags.set_is_invincible(false);
        log::info!("show_players: another player's character was left hidden; shown (its game is in the world)");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rearm_shows_only_a_hidden_copy_that_is_not_warping() {
        // rearm_step(found, show_on, in_world, hidden, faded, warping)
        assert_eq!(rearm_step(false, true, true, true, false, false), Rearm::NoCopy);
        assert_eq!(rearm_step(true, true, true, false, false, false), Rearm::Drawn);
        assert_eq!(rearm_step(true, true, true, true, false, true), Rearm::Warping);
        assert_eq!(rearm_step(true, true, true, true, false, false), Rearm::Shown);
        assert_eq!(rearm_step(true, true, true, true, true, false), Rearm::Shown, "hidden: the draw flag is the step");
    }

    /// Review of the guard: the re-arm keeps show_players' rules, and a copy faded out with its draw flag on (the
    /// departure's fade) is reported as such, not as drawn.
    #[test]
    fn a_rearm_keeps_show_players_rules_and_names_a_fade() {
        assert_eq!(rearm_step(true, false, true, true, false, false), Rearm::ShowPlayersOff);
        assert_eq!(rearm_step(true, true, false, true, false, false), Rearm::NotInWorld);
        assert_eq!(rearm_step(true, true, true, false, true, false), Rearm::Faded);
    }

    #[test]
    fn an_older_builds_load_word_reads_as_unknown() {
        assert_eq!(partner_load_text(0), "L?");
        assert_eq!(partner_load_text(7), "L7");
    }
}
