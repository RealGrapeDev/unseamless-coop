//! Fork (2026-12-02): another player's character comes back after this game's world reload. Run 33
//! (owner: "After the host teleported, the host couldnt see the guest anymore. the guest still could see
//! the host"): the host's trip reloaded its world, which removed the guest's PlayerIns, and the guest
//! never came back although the host still held all of the guest's data (member entry: game data
//! index 0, data state 0xF complete, join_wait 0).
//!
//! Why (static analysis of 2.7.2.0): the game builds a remote player's character in exactly one place,
//! `TestNetStep` `0x140CB1AC0` (protocol 6 or 7): it takes the first member entry (`[G+0x78..G+0x80)`,
//! 0x100 each) with join_wait (+0xEA) set, a game data index (+0xD0) other than -1 and that data ready
//! (`0x140256980(index)`), clears its join_wait (and, for the host's entry, `G+0x160`), and its caller
//! creates the PlayerIns (`0x140B091A0`). join_wait is set once, when a member joins. Vanilla never
//! reloads a world with another player still in it, so nothing sets it again.
//!
//! The fix: while this game's own player is active in a session, a member (not this game) that has a
//! game data index but no character in this game's player set (see "When" below) gets join_wait set
//! again, so the game's own step builds it from the data it already holds. A member is "here" when a
//! remote PlayerIns in the set has its character id (PlayerGameData `character_event_id` = member
//! +0xD4) or its Steam id (PlayerIns `session_manager_player_entry` = member +0x10). At most once per
//! member every [`RETRY_EVERY`]. Live switch `rebuild_players`.
//!
//! Run 34: the rebuilt guest came back with a nameplate but no model. Static analysis: the creator
//! (`0x140B091A0`, `0x140B09268`..) clears a co-op phantom's draw flag (ChrIns+0x1C5 bit 3) at creation,
//! and the arriving player's own game turns it on when its world finishes loading (InGameStart ->
//! event 4069 OnEnableDraw, handler `0x14059D220`: `or [chr+0x1C5], 8`; event 4064 clears the spawn
//! invincibility, bit 4). A rebuild repeats only the creation, so on the first frame a rebuilt member's
//! character exists this game sets its draw flag and clears its invincibility itself, once, unless that
//! player is in the session's in-area warp fade list (its own fade decides then).
//!
//! When (owner: "find the correct moments ... rather than spamming them"): right when this game
//! finishes a load (`world_load`: its reload is what removed the others); a character that went away
//! without a load here gets [`OWN_REENTRY`] for the game's own re-entry first.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use eldenring::cs::{CSSessionManager, LobbyState, WorldChrMan};
use fromsoftware_shared::Subclass;

/// A member's character that went away without this game reloading is given this long for the game's
/// own re-entry (the member's own reload) to bring it back before it is rebuilt.
const OWN_REENTRY: Duration = Duration::from_secs(5);
/// A rebuild that did not bring the character back is tried again after this long.
const RETRY_EVERY: Duration = Duration::from_secs(10);

const MEMBERS_FIRST: usize = 0x78;
const MEMBERS_END: usize = 0x80;
const MEMBER_SIZE: usize = 0x100;
const MEMBER_STEAM_ID: usize = 0x10;
const MEMBER_DATA_INDEX: usize = 0xD0;
const MEMBER_CHR_ID: usize = 0xD4;
const MEMBER_LOCAL: usize = 0xE9;
const MEMBER_JOIN_WAIT: usize = 0xEA;

#[derive(Default)]
struct Watch {
    /// The last finished load of this game acted on (`world_load::seq`).
    seen_load: u32,
    /// Whether this game has been in the world (protocol 6) in the current session. A load finished
    /// before that is the join itself, where the game builds the others on its own (run 35: a rebuild
    /// then made a second copy of the host on the guest).
    in_world: bool,
    /// A finished load not acted on yet (kept while a character is still being built).
    reload_pending: bool,
    /// Whether each member's character was here last frame.
    present: HashMap<u64, bool>,
    /// Members whose character went away while this game did not reload: since when.
    gone_since: HashMap<u64, Instant>,
    /// When each member was last rebuilt.
    rebuilt: HashMap<u64, Instant>,
    /// Rebuilt members whose character is to be shown once it exists.
    show: std::collections::HashSet<u64>,
}

static WATCH: Mutex<Option<Watch>> = Mutex::new(None);
/// When a member's join_wait was last set here (horse_watch's horse_origin_probe: a copy first seen soon after was built
/// by a rebuild).
static LAST_REBUILD: Mutex<Option<Instant>> = Mutex::new(None);

/// How long ago this module last set a member's join_wait, if it has.
pub(crate) fn since_rebuild() -> Option<Duration> {
    LAST_REBUILD.try_lock().ok().and_then(|t| t.map(|t| t.elapsed()))
}

fn peek<T: Copy + Default>(addr: usize) -> T {
    if addr < 0x10000 {
        return T::default();
    }
    // SAFETY: callers pass fields of live game objects.
    unsafe { (addr as *const T).read_volatile() }
}

struct Member {
    entry: usize,
    steam_id: u64,
    chr_id: i32,
}

/// This game's session manager while it is a session's Host or Client in protocol 6 (in the world).
fn session() -> Option<usize> {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| {
        let addr = s as *const CSSessionManager as usize;
        (addr, crate::session::read(s).lobby_state)
    })
    .filter(|(addr, lobby)| matches!(lobby, LobbyState::Host | LobbyState::Client) && peek::<u32>(addr + 0x10) == 6)
    .map(|(addr, _)| addr)
}

/// The member entries that are not this game and have a game data index.
fn other_members(g: usize) -> Vec<Member> {
    let (first, end) = (peek::<usize>(g + MEMBERS_FIRST), peek::<usize>(g + MEMBERS_END));
    if first < 0x10000 || end < first || end - first > MEMBER_SIZE * 8 || (end - first) % MEMBER_SIZE != 0 {
        return Vec::new();
    }
    (first..end)
        .step_by(MEMBER_SIZE)
        .filter(|e| peek::<u8>(e + MEMBER_LOCAL) == 0 && peek::<i32>(e + MEMBER_DATA_INDEX) != -1)
        .map(|e| Member { entry: e, steam_id: peek::<u64>(e + MEMBER_STEAM_ID), chr_id: peek::<i32>(e + MEMBER_CHR_ID) })
        .filter(|m| m.steam_id != 0)
        .collect()
}

/// Whether this game's own player is active, and the (character id, Steam id) of every other player
/// character in its player set (any status but unloaded).
/// Another player's character in this game: (character id, Steam id, PlayerIns address).
type Here = (i32, u64, usize);

fn characters_here() -> Option<(bool, Vec<Here>)> {
    crate::sdk::with_instance::<WorldChrMan, _>(|wcm| {
        let main = wcm.main_player.as_ref();
        let own_active = main.is_some_and(|p| p.superclass().chr_flags1c8.is_active());
        let main = main.map(|p| p.as_ptr() as usize);
        let set = &wcm.player_chr_set;
        let mut others = Vec::new();
        for i in 0..set.capacity as usize {
            // SAFETY: an index inside the set's entry array.
            let entry = unsafe { set.entries.as_ptr().add(i) };
            // SAFETY: plain reads of the entry's pointer and status (raw byte, no enum materialised).
            let (chr, status) = unsafe {
                (
                    std::ptr::read(std::ptr::addr_of!((*entry).chr_ins)),
                    std::ptr::read(std::ptr::addr_of!((*entry).chr_load_status).cast::<u8>()),
                )
            };
            let Some(chr) = chr else { continue };
            // Any status counts (run 35: a character the game just built is at status 0 for its first
            // frame); a removed one leaves the set altogether.
            let _ = status;
            if Some(chr.as_ptr() as usize) == main {
                continue;
            }
            // SAFETY: a PlayerIns in the set (loading or in the world): its game data and session entry
            // pointers are the game's own; both are null-checked before use.
            let (chr_id, steam_id) = unsafe {
                let player = chr.as_ref();
                let data = player.player_game_data.as_ptr();
                let chr_id = if data.is_null() { 0 } else { (*data).character_event_id };
                let session_entry = player.session_manager_player_entry.as_ptr();
                let steam_id = if session_entry.is_null() { 0 } else { (*session_entry).steam_id };
                (chr_id, steam_id)
            };
            others.push((chr_id, steam_id, chr.as_ptr() as usize));
        }
        (own_active, others)
    })
}

/// Every frame on the game thread.
pub fn tick() {
    let _ = catch_unwind(AssertUnwindSafe(watch));
}

fn watch() {
    let Ok(mut guard) = WATCH.try_lock() else { return };
    let state = guard.get_or_insert_with(Watch::default);
    let in_session = crate::sdk::with_instance::<CSSessionManager, _>(|s| {
        matches!(crate::session::read(s).lobby_state, LobbyState::Host | LobbyState::Client)
    })
    .unwrap_or(false);
    if !in_session {
        state.in_world = false;
    }
    let ready = session().filter(|_| crate::solo_rules::live_rebuild_players());
    let here = ready.and_then(|_| characters_here());
    let (Some(g), Some((true, here))) = (ready, here) else {
        state.present.clear();
        state.gone_since.clear();
        return;
    };
    let load = crate::world_load::seq();
    // A load counts only when this game was already in the world in this session (not the join).
    if std::mem::replace(&mut state.seen_load, load) != load && state.in_world {
        state.reload_pending = true;
    }
    state.in_world = true;
    // A character the game is building right now (status 0, not yet identifiable): rebuild nothing
    // this frame.
    let building = here.iter().any(|(chr_id, steam_id, _)| *chr_id <= 0 && *steam_id == 0);
    let reloaded = state.reload_pending && !building;
    if reloaded {
        state.reload_pending = false;
    }
    let members = other_members(g);
    state.present.retain(|id, _| members.iter().any(|m| m.steam_id == *id));
    state.gone_since.retain(|id, _| members.iter().any(|m| m.steam_id == *id));
    let fading = if state.show.is_empty() { Vec::new() } else { fading_ids() };
    for m in &members {
        let found = here.iter().find(|(chr_id, steam_id, _)| (m.chr_id > 0 && *chr_id == m.chr_id) || *steam_id == m.steam_id);
        let was_present = state.present.insert(m.steam_id, found.is_some()).unwrap_or(false);
        if let Some((_, _, addr)) = found {
            state.gone_since.remove(&m.steam_id);
            // The moment a rebuilt character exists: show it once (its own warp fade decides otherwise).
            if state.show.remove(&m.steam_id) && !fading.contains(&m.steam_id) {
                show(*addr, m.chr_id);
            }
            continue;
        }
        if peek::<u8>(m.entry + MEMBER_JOIN_WAIT) != 0 {
            continue;
        }
        let why = if reloaded {
            Some("this game reloaded its world")
        } else {
            if was_present {
                state.gone_since.insert(m.steam_id, Instant::now());
            }
            let gone_long = state.gone_since.get(&m.steam_id).is_some_and(|t| t.elapsed() >= OWN_REENTRY);
            let retry = state.rebuilt.get(&m.steam_id).is_some_and(|t| t.elapsed() >= RETRY_EVERY);
            if gone_long {
                Some("its character went away and the game did not bring it back")
            } else if retry {
                Some("the last rebuild did not bring it back")
            } else {
                None
            }
        };
        let Some(why) = why else { continue };
        if building {
            continue;
        }
        state.gone_since.remove(&m.steam_id);
        state.rebuilt.insert(m.steam_id, Instant::now());
        if let Ok(mut last) = LAST_REBUILD.try_lock() {
            *last = Some(Instant::now());
        }
        state.show.insert(m.steam_id);
        log::info!(
            "rebuild_players: member cid {} (game data index {}) has no character here ({why}); setting its join_wait so the game builds it again",
            m.chr_id,
            peek::<i32>(m.entry + MEMBER_DATA_INDEX)
        );
        // SAFETY: the member entry's own join_wait byte, which the game sets when a member joins and its
        // TestNetStep (0x140CB1AC0) reads and clears on the game thread; this runs on the game thread.
        unsafe { ((m.entry + MEMBER_JOIN_WAIT) as *mut u8).write_volatile(1) };
    }
}

/// Steam ids in the session's in-area warp fade list (their own fade hides and shows them).
fn fading_ids() -> Vec<u64> {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| {
        if s.stay_in_multiplay_area_warp_data.as_ptr().is_null() {
            return Vec::new();
        }
        s.stay_in_multiplay_area_warp_data.player_fade_tracker.iter().map(|e| e.steam_id).collect()
    })
    .unwrap_or_default()
}

/// Show a rebuilt character, once, on the first frame it exists (see the module notes).
fn show(addr: usize, chr_id: i32) {
    // SAFETY: a PlayerIns of this game's player set (status 1-4, found this frame), on the game thread;
    // its own draw and invincibility flag byte (ChrIns+0x1C5).
    let flags = unsafe { &mut (*(addr as *mut eldenring::cs::PlayerIns)).superclass_mut().chr_flags1c5 };
    log::info!(
        "rebuild_players: showing the rebuilt character of cid {chr_id} (draw was {}, invincible was {})",
        flags.enable_render(),
        flags.is_invincible()
    );
    flags.set_enable_render(true);
    flags.set_is_invincible(false);
}
