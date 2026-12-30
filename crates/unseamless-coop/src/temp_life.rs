//! Fork (2026-12-28): a guest's temporary map flags live and end with the map, as in single player
//! (docs/plans/2026-12-28/03-temporary-flags-end-when-their-map-is-left.md, PORT item 188; the pure decisions are
//! `unseamless_core::temp_flags`). Build 27 live: the host went to the Roundtable, the flag "this player is at the
//! Roundtable" (11102790) reached the guest in Stormveil and stayed on through five loads, and every grace offered the
//! guest the table's prompt with its narrow spot.
//!
//! Static analysis of 2.7.2.0 (read-only): the game ends a map's temporary flags itself, at the map's unload
//! (`0x1405D2F40(flag manager, &block)`) and at every load (`0x1405D2E90`), but not while the manager's +0x7C is set. The
//! mode switch into another's world sets it, `0x1405D2AE0` clears it again only in mode 0. Lifting it on a guest is no
//! way: those clears zero the own array, not the per-world buffers a guest reads. So a guest's flags are ended here, with
//! the game's own setter, quietly (no packet, no own-save write of the view's digits 2 and 5).
//!
//! On a guest, in the world, no load or in-place join running:
//! - incoming ([`refuse`], flag_sync's setter hook and its own apply): an "on" for a map that is not loaded here while the
//!   host stands in it becomes off (never the answer about a block this game itself just claimed);
//! - a map that left the loaded list, and at this game's own load end every map a temporary flag was seen on for that is
//!   not loaded, is swept; so are, not loaded here, the maps the host left and the one it entered (its flags can come
//!   before its new place is known here);
//! - maps that just loaded (not the ones loaded again in the same place, whose flags are left alone): world_mirror asks
//!   the host for their temporary flags at once;
//! - a script that only says "the player is in this map" ends on a guest at its first test ([`own_world_end`]): its flag
//!   is set here for this game.
//!
//! Home in place ([`home_switched`]): the game's own rule is switched on again and the maps left since the join are ended
//! by the game's own call.
//!
//! The host's place is its map block in the boss-start list (kind 65, on change), else its last place message, else the
//! place its lobby named at the join. Live switch `temp_flags_follow_map`.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use eldenring::cs::{CSSessionManager, LobbyState};
use unseamless_core::temp_flags as rule;

use crate::world_mirror::OnIds;

/// `void(flag manager)`: +0x7C = 0 when the mode (+0x78) is 0. Whole: cmp dword [rcx+78h],0; jne; mov byte [rcx+7Ch],0; ret.
const TEMP_RULE_ON_OFFSET: usize = 0x1_405d_2ae0 - 0x1_4000_0000;
const TEMP_RULE_ON_PROLOGUE: [u8; 11] = [0x83, 0x79, 0x78, 0x00, 0x75, 0x04, 0xC6, 0x41, 0x7C, 0x00, 0xC3];
/// `void(flag manager, &block id)`: zeroes the block's groups of digits 2, 3 and 5 in the own array; nothing with +0x7C.
const TEMP_BLOCK_END_OFFSET: usize = 0x1_405d_2f40 - 0x1_4000_0000;
const TEMP_BLOCK_END_PROLOGUE: [u8; 16] =
    [0x40, 0x53, 0x41, 0x56, 0x48, 0x83, 0xEC, 0x48, 0x80, 0x79, 0x7C, 0x00, 0x48, 0x8B, 0xDA, 0x4C];

/// The loaded blocks are compared at most this often.
const LOOK_EVERY: Duration = Duration::from_millis(250);
/// Flag groups looked through a frame.
const GROUPS_PER_FRAME: usize = 6;
/// Frames a map's sweep waits for its memory checks before it is given up.
const SWEEP_TRIES: u32 = 1200;
/// Frames a group's writes are tried.
const WRITE_TRIES: u32 = 120;
/// A place message names the host's map this long.
const PLACE_FRESH: Duration = Duration::from_secs(60);
/// Maps remembered at most (the game has about 600).
const MAPS_MAX: usize = 1024;
/// Ids named in one line.
const IDS_SHOWN: usize = 24;
const REFUSED_PER_LOAD: u32 = 20;
const LINES_MAX: u32 = 400;

static BASE: AtomicUsize = AtomicUsize::new(0);
static HOME_READY: AtomicBool = AtomicBool::new(false);
static NO_LIST_SAID: AtomicBool = AtomicBool::new(false);
static LINES: AtomicU32 = AtomicU32::new(0);
static REFUSED_LINES: AtomicU64 = AtomicU64::new(0);

/// Why a map is swept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cause {
    Left,
    LoadEnd,
    Host,
}

struct Sweep {
    map: u32,
    cause: Cause,
    /// Digits done, of [`rule::TEMP_DIGITS`].
    digits: usize,
    cleared: Vec<u32>,
    tries: u32,
}

/// The game thread's own state (locked by [`frame`] alone).
#[derive(Default)]
struct Life {
    /// The maps loaded at the last look (None: a load runs, or the stay just began).
    loaded: Option<Vec<u32>>,
    /// The maps that were loaded when the load began: one of them that is loaded again did not arrive, its flags stay as
    /// they are (a death or a reload in the same map, where the host may still hold a lost fight's flags).
    before_load: Vec<u32>,
    host: Option<u32>,
    looked: Option<Instant>,
    queue: VecDeque<Sweep>,
    /// The load end's sweeps so far: flags cleared.
    load_end: Option<Vec<u32>>,
}
static LIFE: Mutex<Option<Life>> = Mutex::new(None);

/// What [`refuse`] and [`takes_group`] ask: the loaded maps and the host's map; None while nothing may be decided.
static VIEW: Mutex<Option<(Vec<u32>, Option<u32>)>> = Mutex::new(None);
/// The maps a temporary flag was turned on for in this stay (any thread).
static SEEN: Mutex<BTreeSet<u32>> = Mutex::new(BTreeSet::new());
/// The own world's maps loaded when this game joined in place.
static AT_JOIN: Mutex<Vec<u32>> = Mutex::new(Vec::new());
/// Presence flags waiting to be set, and those set (this game's own: the host's answers leave them alone).
static PRESENCE: Mutex<Vec<u32>> = Mutex::new(Vec::new());
static PRESENT: Mutex<Vec<u32>> = Mutex::new(Vec::new());
/// Something above is kept for this stay ([`forget`]).
static KEPT: AtomicBool = AtomicBool::new(false);
/// (event id, its map) -> its presence flag (None: the script is something else), read once.
type Shapes = HashMap<(u32, u32), Option<u32>>;
static SHAPES: Mutex<Option<Shapes>> = Mutex::new(None);

pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    let ok = crate::door_watch::code_matches(base + TEMP_RULE_ON_OFFSET, &TEMP_RULE_ON_PROLOGUE)
        && crate::door_watch::code_matches(base + TEMP_BLOCK_END_OFFSET, &TEMP_BLOCK_END_PROLOGUE);
    HOME_READY.store(ok, Ordering::Relaxed);
    if ok {
        log::info!("temp_flags: the game's own ends of a map's temporary flags are where charted");
    } else {
        log::warn!("temp_flags: the game's own ends of a map's temporary flags differ; after a return home in place they stay until the next load");
    }
}

fn is_guest() -> bool {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state) == Some(LobbyState::Client)
        && crate::flag_sync::this_world_type() != 0
}

fn on() -> bool {
    crate::solo_rules::live_temp_flags_follow_map()
}

fn line(text: impl FnOnce() -> String) {
    if crate::door_watch::take_line(&LINES, LINES_MAX, "temp_flags: lines") {
        log::info!("{}", text());
    }
}

fn ids_text(ids: &[u32]) -> String {
    unseamless_core::world_mirror::ids_text(ids, IDS_SHOWN)
}

/// Whether an "on" that came from the other game stays off here (the setter hook, any thread; never waits).
pub(crate) fn refuse(id: u32) -> bool {
    if !rule::is_temp(id) || !on() {
        return false;
    }
    let Some(refused) = VIEW.try_lock().ok().and_then(|v| v.as_ref().map(|(loaded, host)| !rule::received(id, true, loaded, *host))) else {
        return false;
    };
    if refused && crate::door_watch::take_load_line(&REFUSED_LINES, crate::world_load::seq(), REFUSED_PER_LOAD, "temp_flags: refused flags") {
        log::info!("temp_flags: {id} from the host refused, block {:#x} not loaded here", rule::block_of(id).unwrap_or(0));
    }
    refused
}

/// Whether the host's answer about this temporary group is taken: its map is loaded here (world_mirror).
pub(crate) fn takes_group(group: u32) -> bool {
    let Some(map) = rule::block_of(group.saturating_mul(1000)) else { return false };
    on() && VIEW.lock().is_ok_and(|v| v.as_ref().is_some_and(|(loaded, _)| loaded.contains(&map)))
}

/// A flag was turned on (the setter hook, any thread): its map is swept when it is not loaded.
pub(crate) fn note_on(id: u32) {
    if !rule::is_temp(id) || crate::flag_sync::this_world_type() == 0 {
        return;
    }
    if let Some(map) = rule::block_of(id)
        && let Ok(mut seen) = SEEN.lock()
        && seen.len() < MAPS_MAX
    {
        seen.insert(map);
        KEPT.store(true, Ordering::Relaxed);
    }
}

/// Whether `id` is a presence flag this game set for itself.
pub(crate) fn present(id: u32) -> bool {
    PRESENT.lock().is_ok_and(|p| p.contains(&id))
}

/// An "is this my world" end test is about to end `event` (solo_rules' hook, the game thread): a script whose whole rest is
/// "the player is in this map" has its flag set for this guest.
pub(crate) fn own_world_end(id: u32, event: usize, block: u32) {
    if !on() || !is_guest() {
        return;
    }
    let Some(map) = rule::map_of(block) else { return };
    let known = SHAPES.lock().ok().and_then(|s| s.as_ref().and_then(|s| s.get(&(id, map)).copied()));
    let flag = match known {
        Some(flag) => flag,
        None => {
            let Some(script) = crate::door_watch::short_script(event, 3) else { return };
            let flag = script.as_deref().and_then(|ins| rule::presence_shape(ins, map));
            if let Ok(mut shapes) = SHAPES.lock() {
                shapes.get_or_insert_with(HashMap::new).insert((id, map), flag);
            }
            flag
        }
    };
    if let Some(flag) = flag
        && crate::door_watch::current_index(event) == Some(0)
        && let Ok(mut waiting) = PRESENCE.lock()
        && !waiting.contains(&flag)
    {
        waiting.push(flag);
        KEPT.store(true, Ordering::Relaxed);
    }
}

/// This game joined in place with these blocks of its own world loaded (instant_join.rs).
pub(crate) fn joined(blocks: &[u32]) {
    if let Ok(mut at) = AT_JOIN.lock() {
        *at = rule::maps_of(blocks);
        KEPT.store(true, Ordering::Relaxed);
    }
}

/// The host's map: its newest word, else the last one known, else the place its lobby named at the join.
fn host_map(last: Option<u32>) -> Option<u32> {
    crate::boss_intro::host_block()
        .or_else(|| crate::respawn_target::newest_place().filter(|(_, age)| *age <= PLACE_FRESH).map(|(s, _)| s.block))
        .and_then(rule::map_of)
        .or(last)
        .or_else(|| crate::session_probe::host_dest_block().and_then(rule::map_of))
}

/// The stay is over, or its flags are forgotten.
fn forget() {
    KEPT.store(false, Ordering::Relaxed);
    let _ = LIFE.lock().map(|mut l| *l = None);
    let _ = SEEN.lock().map(|mut s| s.clear());
    let _ = AT_JOIN.lock().map(|mut a| a.clear());
    let _ = PRESENCE.lock().map(|mut p| p.clear());
    let _ = PRESENT.lock().map(|mut p| p.clear());
}

fn seen() -> Vec<u32> {
    SEEN.lock().map(|s| s.iter().copied().collect()).unwrap_or_default()
}

/// Nothing may be decided now (a load, no guest): the next look starts as at a load's end.
fn pause() {
    let _ = VIEW.lock().map(|mut v| *v = None);
    if let Ok(mut life) = LIFE.lock()
        && let Some(l) = life.as_mut()
        && let Some(loaded) = l.loaded.take()
    {
        l.before_load = loaded;
        l.queue.clear();
        l.load_end = None;
        l.looked = None;
        // The scripts of the next load say who is where again.
        let _ = PRESENCE.lock().map(|mut p| p.clear());
        let _ = PRESENT.lock().map(|mut p| p.clear());
    }
}

fn frame() {
    if !on() || !is_guest() {
        pause();
        // Home again (a load, or in place): the stay is over. A lost session that still waits for its way home keeps it.
        if crate::flag_sync::this_world_type() == 0 && KEPT.load(Ordering::Relaxed) {
            forget();
        }
        return;
    }
    let loading = crate::join_speed::loading() || crate::join_speed::in_load() || !crate::world_load::active();
    if loading || crate::instant_join::busy() {
        pause();
        return;
    }
    let Ok(mut guard) = LIFE.lock() else { return };
    let life = guard.get_or_insert_with(Life::default);
    KEPT.store(true, Ordering::Relaxed);
    let now = Instant::now();
    if life.looked.is_none_or(|t| now.saturating_duration_since(t) >= LOOK_EVERY) {
        life.looked = Some(now);
        look(life);
    }
    sweep(life);
    set_presence(life.loaded.as_deref().unwrap_or_default());
}

/// Compare the loaded maps and the host's with the last look: what is swept, and what the host is asked for.
fn look(life: &mut Life) {
    let Some(blocks) = crate::solo_rules::loaded_blocks_cached() else {
        if crate::instant_join::blocks_now().is_none() && !NO_LIST_SAID.swap(true, Ordering::Relaxed) {
            log::warn!("temp_flags: the loaded blocks cannot be listed; a guest's temporary flags stay until a followed reset (build 27)");
        }
        return;
    };
    let maps = rule::maps_of(&blocks);
    if maps.is_empty() {
        return;
    }
    let host = host_map(life.host);
    let load_end = life.loaded.is_none();
    let before = life.loaded.take().unwrap_or_else(|| std::mem::take(&mut life.before_load));
    let mut seen = seen();
    let arrived = rule::arrived(&before, &maps);
    let mut plan: Vec<(u32, Cause)> = Vec::new();
    if load_end {
        life.load_end = Some(Vec::new());
        seen.extend(rule::left(&before, &maps));
        seen.sort_unstable();
        seen.dedup();
        plan.extend(rule::unloaded(&seen, &maps).into_iter().map(|m| (m, Cause::LoadEnd)));
    } else {
        plan.extend(rule::left(&before, &maps).into_iter().map(|m| (m, Cause::Left)));
        if host != life.host {
            plan.extend(rule::host_moved(&seen, &maps, life.host, host).into_iter().map(|m| (m, Cause::Host)));
        }
    }
    for (map, cause) in plan {
        if !life.queue.iter().any(|s| s.map == map) {
            life.queue.push_back(Sweep { map, cause, digits: 0, cleared: Vec::new(), tries: 0 });
        }
    }
    life.host = host;
    life.loaded = Some(maps.clone());
    let _ = VIEW.lock().map(|mut v| *v = Some((maps, host)));
    if !arrived.is_empty() {
        crate::world_mirror::arrive(rule::arrival_groups(&arrived));
    }
}

/// End the on flags of the queued maps, a few groups a frame.
fn sweep(life: &mut Life) {
    let loaded = life.loaded.clone().unwrap_or_default();
    for _ in 0..GROUPS_PER_FRAME {
        let Some(s) = life.queue.front_mut() else { break };
        // It loaded again meanwhile: its flags are its scripts' and the host's answer's.
        let back = loaded.contains(&s.map);
        if !back && s.digits < rule::TEMP_DIGITS.len() {
            match crate::world_mirror::on_ids(rule::group_of_map(s.map, rule::TEMP_DIGITS[s.digits])) {
                OnIds::Ids(ids) => {
                    let (cleared, kept): (Vec<u32>, Vec<u32>) = ids.into_iter().partition(|id| crate::flag_sync::set_temp(*id, false));
                    s.cleared.extend(cleared);
                    // Not writable: its memory check waits, or the group is not a view of the host's world (never written).
                    s.tries += u32::from(!kept.is_empty());
                    if !kept.is_empty() && s.tries < WRITE_TRIES {
                        break;
                    }
                    s.digits += 1;
                    continue;
                }
                // No such group here (a map without one of the digits).
                OnIds::Unread => {
                    s.digits += 1;
                    continue;
                }
                OnIds::Busy => {
                    s.tries += 1;
                    if s.tries < SWEEP_TRIES {
                        break;
                    }
                    line(|| format!("temp_flags: block {:#x} not swept (its flags could not be read)", s.map));
                }
            }
        }
        let Some(done) = life.queue.pop_front() else { break };
        if !back {
            let _ = SEEN.lock().map(|mut s| s.remove(&done.map));
            let _ = PRESENT.lock().map(|mut p| p.retain(|f| rule::block_of(*f) != Some(done.map)));
        }
        let n = done.cleared.len();
        match done.cause {
            Cause::LoadEnd => {
                if let Some(all) = life.load_end.as_mut() {
                    all.extend(done.cleared);
                }
            }
            _ if n == 0 => {}
            Cause::Left => line(|| format!("temp_flags: left block {:#x}, cleared {n} {}", done.map, ids_text(&done.cleared))),
            Cause::Host => line(|| format!("temp_flags: the host's place changed, block {:#x} not loaded here, cleared {n} {}", done.map, ids_text(&done.cleared))),
        }
    }
    if !life.queue.iter().any(|s| s.cause == Cause::LoadEnd)
        && let Some(all) = life.load_end.take()
        && !all.is_empty()
    {
        line(|| format!("temp_flags: load end: cleared {} of unloaded blocks {}", all.len(), ids_text(&all)));
    }
}

/// Set the waiting presence flags of loaded maps (this game only).
fn set_presence(loaded: &[u32]) {
    let ready: Vec<u32> = {
        let Ok(waiting) = PRESENCE.lock() else { return };
        if waiting.is_empty() {
            return;
        }
        waiting.iter().copied().filter(|f| rule::block_of(*f).is_some_and(|m| loaded.contains(&m))).collect()
    };
    let mut set: HashSet<u32> = HashSet::new();
    for flag in ready {
        // Not writable yet (a memory check over its budget): a later frame.
        if !crate::flag_sync::set_temp(flag, true) {
            continue;
        }
        set.insert(flag);
        let new = PRESENT.lock().is_ok_and(|mut p| {
            let new = !p.contains(&flag);
            if new {
                p.push(flag);
            }
            new
        });
        if new {
            line(|| format!("temp_flags: presence flag {flag} set for this game (block {:#x})", rule::block_of(flag).unwrap_or(0)));
        }
    }
    let _ = PRESENCE.lock().map(|mut p| p.retain(|f| !set.contains(f)));
}

/// Every frame on the game thread, before world_mirror's tick.
pub fn tick() {
    let _ = catch_unwind(AssertUnwindSafe(frame));
}

/// The flag manager `fm` is back in the own world's mode with no load (instant_leave's switch home, the game thread): the
/// game ends temporary flags itself again, and the maps left since the join are ended as their unload would have.
pub(crate) fn home_switched(fm: usize) {
    let _ = catch_unwind(|| {
        let base = BASE.load(Ordering::Relaxed);
        if !on() || base == 0 || fm < 0x10000 || !HOME_READY.load(Ordering::Relaxed) {
            return;
        }
        // The own world's blocks at the join, and every map whose flags came on in the own array since (digit 3).
        let mut maps = AT_JOIN.lock().map(|a| a.clone()).unwrap_or_default();
        maps.extend(seen());
        maps.sort_unstable();
        maps.dedup();
        let loaded = rule::maps_of(&crate::instant_join::blocks_now().unwrap_or_default());
        let gone = if loaded.is_empty() { Vec::new() } else { rule::unloaded(&maps, &loaded) };
        // SAFETY: byte-checked game functions (install) on the game thread, right after the game's own mode switch, with
        // the arguments of the game's own callers (the manager; a block id by address, read during the call).
        unsafe {
            std::mem::transmute::<usize, extern "win64" fn(usize)>(base + TEMP_RULE_ON_OFFSET)(fm);
            let end = std::mem::transmute::<usize, extern "win64" fn(usize, *const u32)>(base + TEMP_BLOCK_END_OFFSET);
            for map in &gone {
                end(fm, map);
            }
        }
        log::info!("temp_flags: home in place: the game ends its own temporary flags again; {} block(s) left since the join ended", gone.len());
    });
    pause();
    forget();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_games_own_ends_read_the_same_gate() {
        // `0x1405D2AE0` clears the byte at +0x7C that `0x1405D2F40` asks first.
        assert_eq!(TEMP_RULE_ON_PROLOGUE[8], 0x7C);
        assert_eq!(TEMP_BLOCK_END_PROLOGUE[10], 0x7C);
        assert_eq!(TEMP_RULE_ON_PROLOGUE[2], 0x78, "and only in mode 0");
    }

    /// Outside a stay nothing is refused and no answer is taken.
    #[test]
    fn nothing_is_decided_without_a_view() {
        assert!(!refuse(11_102_790));
        assert!(!takes_group(11_102));
        assert!(!present(11_102_790));
    }
}
