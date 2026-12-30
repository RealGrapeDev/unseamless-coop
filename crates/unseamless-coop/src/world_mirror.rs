//! Fork (build 24): the host's world reaches the guest (docs/plans/2026-12-07c/08-world-mirror-npcs.md, PORT item 133;
//! live switches `world_mirror` and `presence_diff`).
//!
//! Build 23's playthrough: Gostoc stayed hidden on the guest at Stormveil. His setup event 10003700 shows him only when
//! one of 3265-3268 and the map-block spot flag 10009514 are on in the world it runs in, and the guest's view of the
//! host's world never got 10009514: the join packet carries no map-block flags and the game's own flag sync never sends
//! a thousands-digit-9 id (its send-list filter takes digits 2, 3 and 5 only). The NPC quest blocks 3100-4999 (groups
//! 3 and 4) are per-world buffers on a guest filled only by the join packet as well.
//!
//! - Guest (in the host's world, flag world mode 1): after the join, every load, every followed world reset and every
//!   change of its loaded blocks it asks the host ([`KIND_MIRROR_ASK`]) for the thousands-digit-9 group of each loaded
//!   map block (`unseamless_core::world_mirror::spot_group`) and the quest groups; the host's bits come back
//!   ([`KIND_MIRROR_IS`]) and every differing bit is written with the game's setter, quietly (no after_set, no packet,
//!   no home write), only when the group's node is one of the flag manager's per-world buffers, never the own save
//!   (`flag_sync::set_flag_quiet_view`). Never mirrored: flags this game's own event scripts set since its last load,
//!   flags it changed in the last 5 s (its own talk flags on their way to the host), item-lot and shop flags, the flags flag_sync keeps this guest's own. A waiting setup event
//!   then passes by itself: nothing is replayed, no character is touched.
//! - Host (in its own world): answers each ask from the group nodes (its own save's blocks), then re-reads the asked
//!   groups every 0.5 s and sends the ones that changed; forgets a guest at the session's end or when it leaves.
//! - Presence diff (`presence_diff`, log only): with each answer the host sends its current generation's shown
//!   characters (2004[5]) and assets (2005[3]) of the asked blocks (draw_watch.rs); 10 s after a mirror the guest names
//!   each one it hides, with the event and its flag tests (20 a load).
//!
//! An older build logs the kinds 54-56 as unknown and ignores them (flag_sync's progress match). So the host sends
//! answers and pushes only while every other player of the session has asked at least once (an older build never asks),
//! and a guest whose host never answered two asks asks again only at loads.
//!
//! Spec 2026-12-28/03 decision 4 (PORT item 188, live switch `temp_flags_follow_map`): for maps that just loaded a guest
//! also asks at once, without the settle, for the temporary groups (digits 2 and 5: [`arrive`]). The host answers them
//! once and never pushes them; the guest takes only the flags that are ON there and that its own scripts did not set
//! since its load. An older host answers none of them. temp_life.rs reads and ends this game's groups through [`on_ids`].
//!
//! Memory checks (review fix): nothing asks the OS every frame. The per-frame "ready" test reads the flag manager as
//! grace_map does (a pointer check); the work (an ask, an answer, a push, an apply) checks memory through [`readable`]:
//! an address the OS answered for is kept for the (mode switches, load, generation) key, else the last second's regions,
//! else `os_check_budget`'s budgeted ask; over the budget the work waits for a later frame ([`BUSY`]).
//!
//! Build 25 (docs/plans/2026-12-08/10-world-mirror-without-hitches.md, PORT item 152, live switch `mirror_cheap_reads`):
//! build 24's per-read checks cost the host 1285 OS queries of about 14 ms each (18.3 s), all in ONE committed run of
//! the flag manager's heap. Now [`readable`] answers from that heap's range, learned once per (mode switches, load) with
//! one budgeted OS query ([`in_heap`], at most `HEAP_RANGES_MAX`); an address outside it is not read. The host re-reads
//! every 5 s (sooner after a load). And the per-world test: the game's own setup looks up 10,000 keys of the groups
//! 90000-99999 in the `+0x158` tree, so build 24's walk (cap 8192) never finished and every group read "not per-world"
//! (G2: 100 of 100 skipped); with the switch the walk's cap is `WORLD_TREE_MAX`, a whole walk is kept for the load and a
//! partial one is never taken for the whole (switch off: build 24's walk, cap 8192, so off writes nothing build 24 did
//! not). The learned ranges are trusted only while the player is active (a load starts them again).

use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use eldenring::cs::{CSSessionManager, LobbyState};
use unseamless_core::temp_flags;
use unseamless_core::transport::PeerId;
use unseamless_core::world_mirror::{
    self as wm, AskStep, GROUP_BYTES, GroupSkip, NodeRead, QUEST_GROUPS, Skip, Thing, TreeFail, TreeNode, TreeWalk, Why,
};

/// A guest's ask: `"{name}|{seq}.{part}.{parts}.{why}|{group},.."` (id: the ask's number).
pub(crate) const KIND_MIRROR_ASK: u8 = 54;
/// The host's group halves `"{group}.{half}.{hex}"` and the answer's end `"done.{seq}.{groups}.{name}"` (id: the host's
/// send number).
pub(crate) const KIND_MIRROR_IS: u8 = 55;
/// The host's shown characters and assets `"c{entity}:{event};a{entity}:{event}"` (id: the host's send number).
pub(crate) const KIND_PRESENCE: u8 = 56;

/// A trigger waits this long (and the player this long in the world) before the ask: the blocks and the scripts' own
/// setup first.
const SETTLE: Duration = Duration::from_secs(2);
/// The loaded blocks are listed at most this often.
const BLOCKS_EVERY: Duration = Duration::from_secs(2);
/// The host's roster check.
const ROSTER_EVERY: Duration = Duration::from_secs(2);
/// The per-world buffer list is read again after this long (and after every load or mode switch).
const WORLD_TREE_EVERY: Duration = Duration::from_secs(2);
/// Group halves waiting for their other half, at most.
const HALVES_MAX: usize = 256;
/// Whole groups waiting to be applied, at most (a newer answer of a group replaces the older one).
const PENDING_MAX: usize = 128;
/// Groups applied per frame at most.
const APPLY_PER_FRAME: usize = 8;
/// Host send numbers whose joined groups are counted for the end marker, at most.
const JOINED_MAX: usize = 64;
/// Asks in a row the host never answered (none ever this stay) before only loads ask again.
const SILENT_ASKS: u8 = 2;
/// Memory answers kept per key, at most.
const CHECKED_MAX: usize = 8192;

const LINE_MAX: u32 = 1500;
const ASK_LINES_MAX: u32 = 200;
static LINES: AtomicU32 = AtomicU32::new(0);
static ASK_LINES: AtomicU32 = AtomicU32::new(0);
static NO_CHR_SAID: AtomicBool = AtomicBool::new(false);
static BAD_LAYOUT_SAID: AtomicBool = AtomicBool::new(false);
static NO_BLOCKS_SAID: AtomicBool = AtomicBool::new(false);
static SILENT_SAID: AtomicBool = AtomicBool::new(false);
/// A memory check of the work in progress was over `os_check_budget` ([`readable`]): the work waits for a later frame.
static BUSY: AtomicBool = AtomicBool::new(false);
/// `mirror_cheap_reads`: an address of the work in progress lay outside the learned flag heap and was not read (the skip
/// line's reason).
static OUTSIDE: AtomicBool = AtomicBool::new(false);
/// Skip lines per load (build 24: 100 a session, used up in 8 minutes).
const SKIP_LINES_PER_LOAD: u32 = 20;
static SKIP_LOAD_LINES: AtomicU64 = AtomicU64::new(0);
/// The flag heap's learn lines per load.
const HEAP_LINES_PER_LOAD: u32 = 6;
static HEAP_LOAD_LINES: AtomicU64 = AtomicU64::new(0);
/// The per-world tree's read lines per load.
const TREE_LINES_PER_LOAD: u32 = 3;
static TREE_LOAD_LINES: AtomicU64 = AtomicU64::new(0);
/// The host's "not read - outside the heap" lines per load.
const HOST_SKIP_LINES_PER_LOAD: u32 = 20;
static HOST_SKIP_LOAD_LINES: AtomicU64 = AtomicU64::new(0);

struct Ask {
    seq: u32,
    groups: Vec<u32>,
    tries: u8,
    at: Instant,
    why: Why,
    /// Only maps' temporary groups are asked for ([`arrive`]): its answer does not end the join's first answer.
    arrival: bool,
}

#[derive(Default)]
struct Guest {
    /// Asked at least once in this stay (the join's trigger is done).
    joined: bool,
    load: u32,
    generation: u32,
    /// The groups of the last ask.
    groups: Vec<u32>,
    blocks_at: Option<Instant>,
    trigger: Option<(Why, Instant)>,
    /// The temporary groups of maps that just loaded, asked for on the next frame ([`arrive`]).
    arrived: Vec<u32>,
    ask: Option<Ask>,
    seq: u32,
    /// The join's first answer is named group by group (until its end marker came with every group).
    first_answer: bool,
    /// Groups of the join's first answer applied, and how many of them were per-world (the summary line, once a stay).
    first_groups: usize,
    first_per_world: usize,
    first_said: bool,
    /// (host send number, group) -> its halves.
    halves: HashMap<(u32, u32), [Option<Vec<u8>>; 2]>,
    /// Groups joined whole per host send number (the end marker's count is checked against it).
    joined_by_send: HashMap<u32, usize>,
    /// Whole groups waiting to be applied: (group, the host's bits, part of the join's first answer).
    pending: Vec<(u32, [u8; GROUP_BYTES], bool)>,
    /// The host answered at least once in this stay.
    answered: bool,
    /// Asks in a row given up with no answer ever.
    silent: u8,
    diff_due: Option<Instant>,
    /// The host's shown records of its last send.
    shown: (u32, Vec<(Thing, u32, u32)>),
    diff_load: u32,
    diff_lines: usize,
    diff_named: HashSet<(Thing, u32)>,
}

/// A guest's ask waiting for its other parts.
struct Parts {
    seq: u32,
    parts: usize,
    seen: HashSet<usize>,
    groups: Vec<u32>,
    why: Why,
}

/// An answer the host owes (a memory check was over the budget, or another player never asked yet).
struct Owed {
    name: String,
    seq: u32,
    groups: Vec<u32>,
    why: Why,
}

#[derive(Default)]
struct Host {
    /// A guest's name and asked groups.
    peers: HashMap<PeerId, (String, Vec<u32>)>,
    asks: HashMap<PeerId, Parts>,
    /// Answers waiting for a later frame, one per guest.
    owed: HashMap<PeerId, Owed>,
    /// Every guest that asked in this session (it knows the mirror's kinds).
    asked_ever: HashSet<PeerId>,
    /// The session's other players at the last roster check (None: not read yet).
    members: Option<Vec<PeerId>>,
    /// The "held" line was written in this session.
    held_said: bool,
    /// The bits last sent, by group.
    sent: HashMap<u32, [u8; GROUP_BYTES]>,
    pushed_at: Option<Instant>,
    /// The load of the last re-read (`mirror_cheap_reads`: a load re-reads sooner).
    pushed_load: u32,
    roster_at: Option<Instant>,
    send_id: u32,
}

static GUEST: Mutex<Option<Guest>> = Mutex::new(None);
static HOST: Mutex<Option<Host>> = Mutex::new(None);

/// The per-world buffers of the flag manager's `+0x158` tree, with the (mode switches, load) they were read at.
struct WorldTree {
    key: (u32, u32),
    at: Instant,
    buffers: HashSet<usize>,
    /// `mirror_cheap_reads`: the walk gave no whole tree (kept for [`TreeFail::retry_after`]).
    fail: Option<TreeFail>,
}
static WORLD_TREE: Mutex<Option<WorldTree>> = Mutex::new(None);

fn peek<T: Copy + Default>(addr: usize) -> T {
    if addr < 0x10000 {
        return T::default();
    }
    // SAFETY: callers check the range with `door_watch::readable_always` first.
    unsafe { (addr as *const T).read_volatile() }
}

/// Memory answers the OS gave this module, for one (mode switches, load, generation) key.
struct Checked {
    key: (u32, u32, u32),
    answers: HashMap<(usize, usize), bool>,
}
static CHECKED: Mutex<Option<Checked>> = Mutex::new(None);

/// The memory answers' key: (mode switches, load), with draw_watch's generation only when `mirror_cheap_reads` is off
/// (build 24's key, which a world reset cleared).
fn check_key(cheap: bool) -> (u32, u32, u32) {
    wm::cache_key(crate::quest_watch::mode_switches(), crate::world_load::seq(), crate::draw_watch::generation(), cheap)
}

/// The flag heap's ranges learned for one key ([`in_heap`]).
struct Heap {
    key: (u32, u32, u32),
    ranges: Vec<(usize, usize)>,
    /// Learning steps taken for this key (one OS query each at most).
    queries: usize,
}
static HEAP: Mutex<Option<Heap>> = Mutex::new(None);

/// Whether `len` bytes at `addr` can be read. `mirror_cheap_reads` on: inside the learned flag heap ([`in_heap`]), never
/// an OS query per read. Off (build 24): the OS's answer kept for this key, else the last second's regions
/// (`door_watch::readable_cached`), else a budgeted ask (`door_watch::readable_now`). Over the budget: false and
/// [`BUSY`] set (the caller's work waits for a later frame).
fn readable(addr: usize, len: usize) -> bool {
    if addr < 0x10000 {
        return false;
    }
    if crate::solo_rules::live_mirror_cheap_reads() {
        return in_heap(addr, len);
    }
    let key = check_key(false);
    if let Ok(mut c) = CHECKED.lock() {
        let c = c.get_or_insert_with(|| Checked { key, answers: HashMap::new() });
        if c.key != key || c.answers.len() >= CHECKED_MAX {
            c.key = key;
            c.answers.clear();
        }
        if let Some(ok) = c.answers.get(&(addr, len)) {
            return *ok;
        }
    }
    if crate::door_watch::readable_cached(addr, len) {
        return true;
    }
    match crate::door_watch::readable_now(addr, len) {
        Some(ok) => {
            if let Ok(mut c) = CHECKED.lock()
                && let Some(c) = c.as_mut()
                && c.key == key
            {
                c.answers.insert((addr, len), ok);
            }
            ok
        }
        None => {
            BUSY.store(true, Ordering::Relaxed);
            false
        }
    }
}

/// Spec 2026-12-08/10 decision 1: whether `len` bytes at `addr` lie inside the flag manager's heap as learned for this
/// (mode switches, load). The flag manager, its group map (`+0x38`) and its per-world tree (`+0x158`) are game-owned
/// structures that live for the load; PORT item 152: every slow query of build 24's world_mirror on one PC lay in ONE
/// committed run. An address outside the learned ranges is learned with one budgeted OS query (the first of a load asks
/// at the lowest of the address and the two heads, so the run reported reaches over them), at most
/// `HEAP_RANGES_MAX` a load; after that it is not read ([`OUTSIDE`]). Over the OS budget: false and [`BUSY`] (a later
/// frame tries again).
fn in_heap(addr: usize, len: usize) -> bool {
    // Spec 10 review: the ranges are trusted only while the player is active. A load, a reload or a respawn (a dead
    // guest's reload in the host's world keeps flag mode 1, so its applies would go on) may release what the last load
    // held, and the key changes only at the load's end: during one nothing is read, the work waits, and the ranges are
    // learned again after it (door_watch's own research found no proof the game keeps these regions across one).
    if !crate::world_load::active() {
        if let Ok(mut guard) = HEAP.lock() {
            *guard = None;
        }
        BUSY.store(true, Ordering::Relaxed);
        return false;
    }
    let key = check_key(true);
    let (at, first) = {
        let Ok(mut guard) = HEAP.lock() else { return false };
        let h = guard.get_or_insert_with(|| Heap { key, ranges: Vec::new(), queries: 0 });
        if h.key != key {
            *h = Heap { key, ranges: Vec::new(), queries: 0 };
        }
        if wm::in_ranges(&h.ranges, addr, len) {
            return true;
        }
        if h.queries >= wm::HEAP_RANGES_MAX {
            drop(guard);
            // Research 2's fallback past the limit: the last second's regions another module asked about (no OS query).
            if crate::door_watch::readable_cached(addr, len) {
                return true;
            }
            OUTSIDE.store(true, Ordering::Relaxed);
            return false;
        }
        let first = h.ranges.is_empty();
        (if first { lowest_anchor(addr) } else { addr }, first)
    };
    let started = Instant::now();
    // Two steps: whether it is readable at all (mostly the cheap question), then the run it lies in (the slow one). Either
    // may be over the OS budget.
    let answer = match crate::door_watch::readable_now(at, 1) {
        Some(true) => crate::door_watch::span_now(at).map(|span| (true, span)),
        Some(false) => Some((false, None)),
        None => None,
    };
    let ms = started.elapsed().as_secs_f64() * 1000.0;
    let Some((ok, span)) = answer else {
        BUSY.store(true, Ordering::Relaxed);
        return false;
    };
    let (kept, inside, queries, ranges) = {
        let Ok(mut guard) = HEAP.lock() else { return false };
        let Some(h) = guard.as_mut().filter(|h| h.key == key) else { return false };
        h.queries += 1;
        let kept = span.is_some_and(|(base, end)| wm::learn_range(&mut h.ranges, base, end));
        (kept, wm::in_ranges(&h.ranges, addr, len), h.queries, h.ranges.clone())
    };
    let load = crate::world_load::seq();
    if crate::door_watch::take_load_line(&HEAP_LOAD_LINES, load, HEAP_LINES_PER_LOAD, "world_mirror: flag heap lines") {
        match (kept, span) {
            (true, Some((base, end))) if first => {
                log::info!("world_mirror: flag heap {base:#x}+{:#x} learned ({ms:.1} ms, 1 query)", end - base)
            }
            (true, _) => log::info!(
                "world_mirror: flag heap now {} ({ms:.1} ms, query {queries} of this load, asked at {at:#x})",
                ranges.iter().map(|(b, e)| format!("{b:#x}+{:#x}", e - b)).collect::<Vec<_>>().join(", ")
            ),
            (false, _) => {
                let why = if !ok {
                    "the OS calls it unreadable"
                } else if span.is_none() {
                    "its region was not kept"
                } else {
                    "the range limit"
                };
                let tail = if first { " - no reads this load until another address is learned" } else { "" };
                log::info!("world_mirror: flag heap not learned at {at:#x} ({why}; query {queries} of this load){tail}");
            }
        }
    }
    if !inside {
        // The anchor lay in another run: the address itself is learned on a later frame (the work waits); else it is
        // outside the heap.
        let flag = if at != addr && queries < wm::HEAP_RANGES_MAX { &BUSY } else { &OUTSIDE };
        flag.store(true, Ordering::Relaxed);
    }
    inside
}

/// The first learning query's address: the lowest of `addr` and the flag manager's map and per-world tree heads (read
/// as `mode_cheap` reads the manager), so the run the OS reports from there reaches over them.
fn lowest_anchor(addr: usize) -> usize {
    let fm = crate::flag_sync::flag_manager();
    if fm < 0x10000 {
        return addr;
    }
    [addr, peek::<usize>(fm + 0x38), peek::<usize>(fm + 0x158)].into_iter().filter(|a| *a >= 0x10000).min().unwrap_or(addr)
}

/// The flag manager's world mode for the per-frame "ready" test, read as grace_map reads the manager every frame (a
/// pointer check, no OS ask); 0 when there is none or its groups are not 1000 flags of [`GROUP_BYTES`] bytes.
fn mode_cheap() -> u32 {
    let fm = crate::flag_sync::flag_manager();
    let layout = fm >= 0x10000 && peek::<u32>(fm + 0x1c) == wm::GROUP_FLAGS && peek::<u32>(fm + 0x20) as usize == GROUP_BYTES;
    if layout { mode(fm) } else { 0 }
}

fn lobby() -> Option<LobbyState> {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state)
}

/// The flag manager, when its groups are 1000 flags of [`GROUP_BYTES`] bytes (said once otherwise).
fn flag_man() -> Option<usize> {
    let fm = crate::flag_sync::flag_manager();
    // `mirror_cheap_reads`: the manager itself is the game's live singleton, read unchecked every frame by `mode_cheap`
    // (as grace_map does); its heap range is learned from its heads ([`in_heap`]).
    if fm < 0x10000 || (!crate::solo_rules::live_mirror_cheap_reads() && !readable(fm, 0x168)) {
        return None;
    }
    if peek::<u32>(fm + 0x1c) != wm::GROUP_FLAGS || peek::<u32>(fm + 0x20) as usize != GROUP_BYTES {
        if !BAD_LAYOUT_SAID.swap(true, Ordering::Relaxed) {
            log::warn!("world_mirror: the flag groups are not 1000 flags of {GROUP_BYTES} bytes; no mirror");
        }
        return None;
    }
    Some(fm)
}

/// The flag world mode (`+0x78`: 1 = a guest in another's world).
fn mode(fm: usize) -> u32 {
    peek::<u32>(fm + 0x78)
}

/// A group's node in the flag manager's map (`+0x38`, the getter's own search), each node checked before it is read.
fn node(fm: usize, group: u32) -> Option<usize> {
    let head = peek::<usize>(fm + 0x38);
    if !readable(head, 0x30) {
        return None;
    }
    let mut best = head;
    let mut cur = peek::<usize>(head + 8);
    for _ in 0..64 {
        if !readable(cur, 0x30) || peek::<u8>(cur + 0x19) != 0 {
            break;
        }
        if peek::<u32>(cur + 0x20) < group {
            cur = peek::<usize>(cur + 0x10);
        } else {
            best = cur;
            cur = peek::<usize>(cur);
        }
    }
    (best != head && peek::<u32>(best + 0x20) == group && readable(best, 0x38)).then_some(best)
}

/// Whether `buffer` is one of the per-world tree's buffers (`+0x158`: the value at `+0x28`; PORT item 152: the layout the
/// game's own lookups use, `0x1405CE720` / `0x1405D1AF0` / `0x1405D24E0`, which hand that value to the type-2 node's
/// `+0x30` through `0x1405FAE70`). None when the tree cannot be read whole. The tree is read again after every load or
/// flag mode switch; with `mirror_cheap_reads` a buffer found stays found for the key, and a miss reads it again after
/// [`WORLD_TREE_EVERY`] (build 24: any answer after [`WORLD_TREE_EVERY`]).
fn in_world_tree(fm: usize, buffer: usize) -> Option<bool> {
    let key = (crate::quest_watch::mode_switches(), crate::world_load::seq());
    let cheap = crate::solo_rules::live_mirror_cheap_reads();
    if let Ok(t) = WORLD_TREE.lock()
        && let Some(t) = t.as_ref()
        && t.key == key
    {
        match (t.fail, cheap) {
            // Spec 10 review: a failed walk is kept too (each apply walked the whole tree again in build 24).
            (Some(fail), true) => {
                if fail.retry_after().is_none_or(|d| t.at.elapsed() < d) {
                    fail_flag(fail);
                    return None;
                }
            }
            (Some(_), false) => {}
            (None, _) => {
                let found = t.buffers.contains(&buffer);
                if (cheap && found) || t.at.elapsed() < WORLD_TREE_EVERY {
                    return Some(found);
                }
            }
        }
    }
    world_buffers(fm, cheap).map(|b| b.contains(&buffer))
}

/// A kept failure's flag for the caller: over the budget waits ([`BUSY`]), outside the heap names that reason.
fn fail_flag(fail: TreeFail) {
    match fail {
        TreeFail::Busy => BUSY.store(true, Ordering::Relaxed),
        TreeFail::Outside => OUTSIDE.store(true, Ordering::Relaxed),
        TreeFail::Unreadable | TreeFail::TooBig => {}
    }
}

/// Read every buffer of the per-world tree and keep the list ([`wm::walk_tree`]). None when the tree cannot be read
/// whole. `cheap` (`mirror_cheap_reads`): cap `WORLD_TREE_MAX`, the first node not read ends the walk (a partial tree is
/// never kept as the whole one), and a failure is kept for its [`TreeFail::retry_after`]. Off: build 24's walk (cap 8192,
/// unread nodes skipped, nothing kept but a whole walk).
fn world_buffers(fm: usize, cheap: bool) -> Option<HashSet<usize>> {
    let key = (crate::quest_watch::mode_switches(), crate::world_load::seq());
    let started = Instant::now();
    let head = peek::<usize>(fm + 0x158);
    // This walk's own budget refusals (a stale BUSY of earlier work is kept for the caller, not taken for this walk's).
    let busy_before = BUSY.swap(false, Ordering::Relaxed);
    let why_not = || {
        if BUSY.load(Ordering::Relaxed) {
            NodeRead::Busy
        } else if OUTSIDE.load(Ordering::Relaxed) {
            NodeRead::Outside
        } else {
            NodeRead::Unreadable
        }
    };
    let walk = if readable(head, 0x30) {
        let cap = if cheap { wm::WORLD_TREE_MAX } else { wm::WORLD_TREE_MAX_OLD };
        wm::walk_tree(head, peek::<usize>(head + 8), cap, cheap, |n| {
            if readable(n, 0x30) {
                NodeRead::Read(TreeNode {
                    nil: peek::<u8>(n + 0x19) != 0,
                    left: peek::<usize>(n),
                    right: peek::<usize>(n + 0x10),
                    buffer: peek::<usize>(n + 0x28),
                })
            } else {
                why_not()
            }
        })
    } else {
        TreeWalk::Failed(match why_not() {
            NodeRead::Busy => TreeFail::Busy,
            NodeRead::Outside => TreeFail::Outside,
            _ => TreeFail::Unreadable,
        })
    };
    let busy_now = BUSY.load(Ordering::Relaxed);
    BUSY.store(busy_before || busy_now, Ordering::Relaxed);
    let ms = started.elapsed().as_secs_f64() * 1000.0;
    let load = crate::world_load::seq();
    let take = || crate::door_watch::take_load_line(&TREE_LOAD_LINES, load, TREE_LINES_PER_LOAD, "world_mirror: per-world tree lines");
    // PORT item 152's open check: the 10,000 keys of the groups 90000-99999 are in the tree when [flagman+0x190] is set
    // (the manager read as `mode_cheap` reads it).
    let wide = || if peek::<u64>(fm + 0x190) != 0 { "set" } else { "clear" };
    match walk {
        TreeWalk::Whole { buffers, nodes, unread } => {
            if take() {
                let wide = wide();
                log::info!(
                    "world_mirror: per-world tree read: {nodes} nodes, {} buffers, {unread} node(s) not read ({ms:.2} ms, flagman+0x190 {wide})",
                    buffers.len()
                );
            }
            if let Ok(mut t) = WORLD_TREE.lock() {
                *t = Some(WorldTree { key, at: Instant::now(), buffers: buffers.clone(), fail: None });
            }
            Some(buffers)
        }
        TreeWalk::Failed(fail) => {
            if fail != TreeFail::Busy && take() {
                log::info!("world_mirror: per-world tree not read whole - {} ({ms:.2} ms, flagman+0x190 {})", fail.word(), wide());
            }
            if cheap {
                fail_flag(fail);
                if let Ok(mut t) = WORLD_TREE.lock() {
                    *t = Some(WorldTree { key, at: Instant::now(), buffers: HashSet::new(), fail: Some(fail) });
                }
            }
            None
        }
    }
}

/// The per-world buffer a group points at on this game, when it is one (type 2, a buffer of the `+0x158` tree, not
/// grace_map's overlay) and readable; else why not (the skip line's reason, decision 4).
fn view_buffer(fm: usize, group: u32) -> Result<usize, GroupSkip> {
    OUTSIDE.store(false, Ordering::Relaxed);
    let found = node(fm, group).map(|n| (peek::<u32>(n + 0x28), peek::<usize>(n + 0x30)));
    let overlaid = crate::grace_map::is_overlaid(group);
    let in_tree = match found {
        Some((2, buffer)) if !overlaid => in_world_tree(fm, buffer),
        _ => Some(false),
    };
    if let Some(why) = wm::skip_reason(OUTSIDE.load(Ordering::Relaxed), found.map(|f| f.0), overlaid, in_tree) {
        return Err(why);
    }
    let buffer = found.map_or(0, |f| f.1);
    if readable(buffer, GROUP_BYTES) {
        Ok(buffer)
    } else if OUTSIDE.load(Ordering::Relaxed) {
        Err(GroupSkip::OutsideHeap)
    } else {
        Err(GroupSkip::BufferUnreadable)
    }
}

/// Whether a write to a flag of `group` reaches only this guest's view of another's world (flag_sync's
/// `set_flag_quiet_view`): flag world mode 1 and a per-world group node.
pub(crate) fn writable_here(group: u32) -> bool {
    flag_man().is_some_and(|fm| mode(fm) == 1 && view_buffer(fm, group).is_ok())
}

/// A group's bits as this game holds them: its own save's block (type 1) or its buffer (type 2).
fn read_group(fm: usize, group: u32) -> Option<[u8; GROUP_BYTES]> {
    let n = node(fm, group)?;
    let at = match peek::<u32>(n + 0x28) {
        1 => {
            let blocks = peek::<usize>(fm + 0x28);
            if blocks < 0x10000 {
                return None;
            }
            blocks + peek::<u32>(n + 0x30) as usize * GROUP_BYTES
        }
        2 => peek::<usize>(n + 0x30),
        _ => return None,
    };
    if !readable(at, GROUP_BYTES) {
        return None;
    }
    let mut out = [0u8; GROUP_BYTES];
    for (i, b) in out.iter_mut().enumerate() {
        *b = peek::<u8>(at + i);
    }
    Some(out)
}

/// The host's read of a group ([`read_group`]); with `mirror_cheap_reads`, a group left out because an address lay
/// outside the learned heap is named (spec 10 review; a few lines a load).
fn host_read(fm: usize, group: u32) -> Option<[u8; GROUP_BYTES]> {
    OUTSIDE.store(false, Ordering::Relaxed);
    let bits = read_group(fm, group);
    if bits.is_none()
        && OUTSIDE.load(Ordering::Relaxed)
        && crate::door_watch::take_load_line(
            &HOST_SKIP_LOAD_LINES,
            crate::world_load::seq(),
            HOST_SKIP_LINES_PER_LOAD,
            "world_mirror: groups not read on the host",
        )
    {
        log::info!("world_mirror: group {group} not read on the host - {}", GroupSkip::OutsideHeap.word());
    }
    bits
}

/// The groups a guest asks for (pure): each loaded block's spot group, sorted, no repeats, then the quest groups.
fn wanted_groups(blocks: &[u32]) -> Vec<u32> {
    let mut groups: Vec<u32> = blocks.iter().filter_map(|b| wm::spot_group(*b)).collect();
    groups.sort_unstable();
    groups.dedup();
    for q in QUEST_GROUPS {
        if !groups.contains(&q) {
            groups.push(q);
        }
    }
    groups
}

/// Whether the host answers a group a guest asked for (pure): a quest group, a block's spot group or a map's temporary
/// group (spec 2026-12-28/03), nothing else (an ask is never a way to read the host's other flags).
fn answers(group: u32) -> bool {
    QUEST_GROUPS.contains(&group) || (group >= 10_000 && group % 10 == wm::SPOT_DIGIT) || temp_flags::is_view_group(group)
}

/// The groups the host keeps for a guest and pushes when they change (pure): the answered ones without the temporary
/// ones, which the game's own sync carries once the guest is there.
fn pushed_groups(asked: &[u32]) -> Vec<u32> {
    asked.iter().copied().filter(|g| !temp_flags::is_view_group(*g)).collect()
}

/// The ask that also carries the temporary groups of maps that just loaded (pure). `open`: the ask still waiting for its
/// answer (its groups go along, so its retries do not lose them), with why and whether it was an arrival's alone;
/// `have`: the groups of the last whole ask, repeated so that the host goes on pushing them. Returns the new ask's groups,
/// why and whether it is an arrival's alone.
fn arrival_ask(open: Option<(&[u32], Why, bool)>, have: &[u32], arrived: &[u32]) -> (Vec<u32>, Why, bool) {
    let (mut groups, why, alone) = match open {
        Some((groups, why, alone)) => (groups.to_vec(), if alone { Why::Blocks } else { why }, alone),
        None => (have.to_vec(), Why::Blocks, true),
    };
    for g in arrived {
        if !groups.contains(g) {
            groups.push(*g);
        }
    }
    (groups, why, alone)
}

/// The groups the host answers (pure): the asked ones it answers at all ([`answers`]); for a change of the guest's
/// blocks only those it did not ask for before (the others it already has, and their changes are pushed).
fn answer_groups(why: Why, asked: &[u32], before: &[u32]) -> Vec<u32> {
    asked.iter().copied().filter(|g| answers(*g) && (why != Why::Blocks || !before.contains(g))).collect()
}

/// Whether the host may send the mirror's kinds (pure): every other player of the session asked at least once (an
/// older build would log each chunk as an unknown kind); an unread roster holds nothing back.
fn all_asked(members: Option<&[PeerId]>, asked_ever: &HashSet<PeerId>) -> bool {
    members.is_none_or(|m| m.iter().all(|p| asked_ever.contains(p)))
}

/// Whether a guest that the host never answered still asks for this trigger (pure): after [`SILENT_ASKS`] silent asks
/// only the join and loads ask.
fn asks_for(why: Why, silent: u8) -> bool {
    silent < SILENT_ASKS || matches!(why, Why::Join | Why::Load)
}

/// The stronger of two pending triggers (pure): join, then load, reset, blocks.
fn stronger(a: Why, b: Why) -> Why {
    let rank = |w: Why| match w {
        Why::Join => 0,
        Why::Load => 1,
        Why::Reset => 2,
        Why::Blocks => 3,
        Why::Again => 4,
    };
    if rank(b) < rank(a) { b } else { a }
}

/// An event's flag tests with this game's values (pure): `3265-3268 (1 on), 10009514 off`.
fn flags_text(tests: &[(u32, u32)], value: impl Fn(u32) -> Option<bool>) -> String {
    if tests.is_empty() {
        return "none read".to_string();
    }
    tests
        .iter()
        .map(|&(a, b)| {
            if a == b {
                format!("{a} {}", value(a).map_or("?", |v| if v { "on" } else { "off" }))
            } else {
                let on = (a..=b.min(a.saturating_add(99))).filter(|f| value(*f) == Some(true)).count();
                format!("{a}-{b} ({on} on)")
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// `world_mirror: sent groups [..] ({n} on) to {peer} - {why}` (pure).
fn sent_line(groups: &[(u32, [u8; GROUP_BYTES])], to: &str, why: &str) -> String {
    let on: usize = groups.iter().map(|(g, b)| wm::on_ids(*g, b).len()).sum();
    let ids: Vec<u32> = groups.iter().map(|(g, _)| *g).collect();
    format!("world_mirror: sent groups {} ({on} on) to {to} - {why}", wm::ids_text(&ids, 40))
}

/// The answer's end marker read back (pure): (the ask's number, the groups sent, the asker's name).
fn done_marker(text: &str) -> Option<(u32, usize, &str)> {
    let mut parts = text.strip_prefix("done.")?.splitn(3, '.');
    let seq = parts.next()?.parse::<u32>().ok()?;
    let groups = parts.next()?.parse::<usize>().ok()?;
    Some((seq, groups, parts.next()?))
}

/// This game is host or guest of a session (set each frame by [`tick`]; draw_watch keeps enables only then).
static IN_SESSION: AtomicBool = AtomicBool::new(false);

/// Whether this game was in a session at its last frame (draw_watch.rs: presence_diff's keep path).
pub(crate) fn in_session() -> bool {
    IN_SESSION.load(Ordering::Relaxed)
}

/// Per frame on the game thread.
pub fn tick() {
    let _ = catch_unwind(AssertUnwindSafe(frame));
}

fn frame() {
    let lobby = lobby();
    IN_SESSION.store(matches!(lobby, Some(LobbyState::Host | LobbyState::Client)), Ordering::Relaxed);
    if lobby != Some(LobbyState::Client)
        && let Ok(mut g) = GUEST.lock()
        && g.is_some()
    {
        *g = None;
    }
    if lobby != Some(LobbyState::Host)
        && let Ok(mut h) = HOST.lock()
        && h.is_some()
    {
        *h = None;
    }
    match lobby {
        Some(LobbyState::Client) => guest_frame(),
        Some(LobbyState::Host) => host_frame(),
        _ => {}
    }
}

fn guest_frame() {
    let away = crate::flag_sync::this_world_type() != 0;
    let ready = away && mode_cheap() == 1 && crate::solo_rules::live_world_mirror();
    let mut send: Option<(u32, Why, Vec<u32>)> = None;
    let mut gave_up: Option<(Vec<u32>, bool)> = None;
    let mut diff_now = false;
    let apply: Vec<(u32, [u8; GROUP_BYTES], bool)>;
    {
        let Ok(mut guard) = GUEST.lock() else { return };
        let g = guard.get_or_insert_with(Guest::default);
        if !ready {
            // Back home: the next stay in another's world starts as a join.
            if !away && g.joined {
                *g = Guest::default();
            }
            return;
        }
        let now = Instant::now();
        let (load, generation) = (crate::world_load::seq(), crate::draw_watch::generation());
        let trigger = |g: &mut Guest, why: Why| {
            if !asks_for(why, g.silent) {
                return;
            }
            let why = g.trigger.map_or(why, |(old, _)| stronger(old, why));
            g.trigger = Some((why, now));
        };
        if !g.joined {
            g.joined = true;
            g.first_answer = true;
            (g.load, g.generation) = (load, generation);
            trigger(g, Why::Join);
        } else if load != g.load {
            (g.load, g.generation) = (load, generation);
            trigger(g, Why::Load);
        } else if generation != g.generation {
            g.generation = generation;
            trigger(g, Why::Reset);
        }
        let in_world = crate::flag_sync::in_world_for().is_some_and(|d| d >= SETTLE) && !crate::instant_join::busy();
        // The blocks, at most every 2 s, only while the player is in the world. Without instant_join's checked calls
        // the list is empty: the quest groups only (said once).
        let mut blocks: Option<Vec<u32>> = None;
        if in_world && g.blocks_at.is_none_or(|t| now.duration_since(t) >= BLOCKS_EVERY) {
            g.blocks_at = Some(now);
            blocks = Some(crate::instant_join::blocks_now().unwrap_or_else(|| {
                if !NO_BLOCKS_SAID.swap(true, Ordering::Relaxed) {
                    log::warn!("world_mirror: the loaded blocks cannot be listed (instant_join's calls are not checked) - quest groups only");
                }
                Vec::new()
            }));
            if let Some(list) = &blocks
                && g.trigger.is_none()
                && !g.groups.is_empty()
                && !list.is_empty()
                && wanted_groups(list) != g.groups
            {
                trigger(g, Why::Blocks);
            }
        }
        if let Some((why, at)) = g.trigger
            && now.duration_since(at) >= SETTLE
            && let Some(list) = blocks
        {
            g.trigger = None;
            g.seq = g.seq.wrapping_add(1);
            let mut groups = wanted_groups(&list);
            g.groups = groups.clone();
            // The temporary groups an arrival asked for and that were not answered yet go along.
            let open = g.ask.take().map(|a| a.groups).unwrap_or_default();
            groups.extend(open.into_iter().chain(std::mem::take(&mut g.arrived)).filter(|t| temp_flags::is_view_group(*t)));
            g.ask = Some(Ask { seq: g.seq, groups: groups.clone(), tries: 1, at: now, why, arrival: false });
            send = Some((g.seq, why, groups));
        } else if !g.arrived.is_empty() && crate::world_load::active() && !crate::instant_join::busy() {
            let arrived = std::mem::take(&mut g.arrived);
            if asks_for(Why::Blocks, g.silent) {
                g.seq = g.seq.wrapping_add(1);
                let open = g.ask.as_ref().map(|a| (a.groups.as_slice(), a.why, a.arrival));
                let (groups, why, arrival) = arrival_ask(open, &g.groups, &arrived);
                g.ask = Some(Ask { seq: g.seq, groups: groups.clone(), tries: 1, at: now, why, arrival });
                send = Some((g.seq, why, groups));
            }
        } else if let Some(ask) = g.ask.as_mut() {
            match wm::ask_step(ask.tries, now.duration_since(ask.at)) {
                AskStep::Wait => {}
                AskStep::Again => {
                    ask.tries += 1;
                    ask.at = now;
                    send = Some((ask.seq, Why::Again, ask.groups.clone()));
                }
                AskStep::GiveUp => {
                    let groups = ask.groups.clone();
                    g.ask = None;
                    let mut quiet_now = false;
                    if !g.answered {
                        g.silent = g.silent.saturating_add(1);
                        quiet_now = g.silent == SILENT_ASKS;
                    }
                    gave_up = Some((groups, quiet_now));
                }
            }
        }
        if g.diff_due.is_some_and(|t| now >= t) {
            g.diff_due = None;
            diff_now = true;
        }
        let n = g.pending.len().min(APPLY_PER_FRAME);
        apply = g.pending.drain(..n).collect();
    }
    if let Some((seq, why, groups)) = send {
        for chunk in wm::encode_ask(&crate::flag_sync::own_name(), seq, why, &groups) {
            crate::progress::report(KIND_MIRROR_ASK, seq, chunk);
        }
        if crate::door_watch::take_line(&ASK_LINES, ASK_LINES_MAX, "world_mirror: asks") {
            log::info!("world_mirror: asked the host for groups {} - {} (ask {seq})", wm::ids_text(&groups, 40), why.word());
        }
    }
    if let Some((groups, quiet_now)) = gave_up {
        if crate::door_watch::take_line(&ASK_LINES, ASK_LINES_MAX, "world_mirror: asks") {
            log::info!("world_mirror: no answer from the host after {} tries ({})", wm::ASK_TRIES, wm::ids_text(&groups, 40));
        }
        if quiet_now && !SILENT_SAID.swap(true, Ordering::Relaxed) {
            log::info!(
                "world_mirror: the host never answered {SILENT_ASKS} asks (an older build, or its mirror off) - asking again only after a load in its world"
            );
        }
    }
    // The answers that came, a few groups a frame; a group whose memory checks are over the budget waits.
    let mut left: Vec<(u32, [u8; GROUP_BYTES], bool)> = Vec::new();
    let mut busy = false;
    let (mut first_groups, mut first_per_world) = (0usize, 0usize);
    for (group, bits, first) in apply {
        if busy {
            left.push((group, bits, first));
            continue;
        }
        match apply_group(group, &bits, first) {
            Applied::Busy => {
                busy = true;
                left.push((group, bits, first));
            }
            Applied::Done { per_world } => {
                if first {
                    first_groups += 1;
                    first_per_world += usize::from(per_world);
                }
            }
        }
    }
    let mut first_done: Option<(usize, usize)> = None;
    if let Ok(mut guard) = GUEST.lock()
        && let Some(g) = guard.as_mut()
    {
        if !left.is_empty() {
            left.append(&mut g.pending);
            g.pending = left;
        }
        g.first_groups += first_groups;
        g.first_per_world += first_per_world;
        // Spec 2026-12-08/10: one line when the join's first answer is applied whole (its end marker came and no group
        // of it waits).
        if !g.first_answer && !g.first_said && g.first_groups > 0 && !g.pending.iter().any(|p| p.2) {
            g.first_said = true;
            first_done = Some((g.first_per_world, g.first_groups));
        }
    }
    if let Some((per_world, groups)) = first_done {
        log::info!("world_mirror: first answer after the join: {per_world} groups per-world (of {groups} applied)");
    }
    if diff_now {
        presence_diff();
    }
}

fn host_frame() {
    if !crate::solo_rules::live_world_mirror() || crate::flag_sync::this_world_type() != 0 {
        return;
    }
    let now = Instant::now();
    let roster_due = {
        let Ok(mut guard) = HOST.lock() else { return };
        let h = guard.get_or_insert_with(Host::default);
        let due = h.roster_at.is_none_or(|t| now.duration_since(t) >= ROSTER_EVERY);
        if due {
            h.roster_at = Some(now);
        }
        due
    };
    if roster_due {
        forget_gone_peers();
    }
    // The answers owed first (one a frame).
    let owed: Option<(PeerId, Owed)> = {
        let Ok(mut guard) = HOST.lock() else { return };
        let Some(h) = guard.as_mut() else { return };
        let open = all_asked(h.members.as_deref(), &h.asked_ever);
        if !open && !h.owed.is_empty() && !h.held_said {
            h.held_said = true;
            log::info!("world_mirror: answers held - a player in the session never asked (an older build, or its mirror off)");
        }
        let key = if open { h.owed.keys().next().copied() } else { None };
        key.and_then(|p| h.owed.remove(&p).map(|o| (p, o)))
    };
    if let Some((peer, o)) = owed
        && !answer(&o)
        && let Ok(mut guard) = HOST.lock()
        && let Some(h) = guard.as_mut()
    {
        h.owed.entry(peer).or_insert(o);
    }
    let (union, names) = {
        let Ok(mut guard) = HOST.lock() else { return };
        let Some(h) = guard.as_mut() else { return };
        // Decision 3 (`mirror_cheap_reads`): every 5 s, sooner after a load; off: build 24's 0.5 s.
        let load = crate::world_load::seq();
        let due = if crate::solo_rules::live_mirror_cheap_reads() {
            wm::host_reread_due(h.pushed_at.map(|t| now.duration_since(t)), h.pushed_load != load)
        } else {
            h.pushed_at.is_none_or(|t| now.duration_since(t) >= wm::PUSH_EVERY)
        };
        if h.peers.is_empty() || !due || !all_asked(h.members.as_deref(), &h.asked_ever) {
            return;
        }
        h.pushed_at = Some(now);
        h.pushed_load = load;
        let mut union: Vec<u32> = h.peers.values().flat_map(|(_, g)| g.iter().copied()).collect();
        union.sort_unstable();
        union.dedup();
        let names: Vec<String> = h.peers.values().map(|(n, _)| n.clone()).collect();
        (union, names)
    };
    if union.is_empty() {
        return;
    }
    // A group whose memory checks are over the budget is compared on a later push.
    BUSY.store(false, Ordering::Relaxed);
    let Some(fm) = flag_man() else { return };
    let read: Vec<(u32, [u8; GROUP_BYTES])> = union.iter().filter_map(|g| host_read(fm, *g).map(|b| (*g, b))).collect();
    let changed: Vec<(u32, [u8; GROUP_BYTES])> = {
        let Ok(mut guard) = HOST.lock() else { return };
        let Some(h) = guard.as_mut() else { return };
        let changed: Vec<(u32, [u8; GROUP_BYTES])> = read.into_iter().filter(|(g, b)| h.sent.get(g) != Some(b)).collect();
        for (g, b) in &changed {
            h.sent.insert(*g, *b);
        }
        changed
    };
    if changed.is_empty() {
        return;
    }
    let id = next_send_id();
    send_groups(id, &changed);
    if crate::door_watch::take_line(&LINES, LINE_MAX, "world_mirror: lines") {
        log::info!("{}", sent_line(&changed, &names.join(", "), "change"));
    }
}

/// The host forgets a guest that is no longer in the session's roster, and keeps the roster for [`all_asked`].
fn forget_gone_peers() {
    let members: Option<Vec<u64>> = crate::sdk::with_instance::<CSSessionManager, _>(|s| {
        s.players.iter().filter(|p| !p.is_local_player).map(|p| p.base.steam_id).collect::<Vec<u64>>()
    });
    let Some(members) = members else { return };
    let Ok(mut guard) = HOST.lock() else { return };
    let Some(h) = guard.as_mut() else { return };
    let gone: Vec<PeerId> = h.peers.keys().filter(|p| !members.contains(p)).copied().collect();
    for p in gone {
        if let Some((name, _)) = h.peers.remove(&p) {
            log::info!("world_mirror: {name} left - its groups are no longer sent");
        }
        h.asks.remove(&p);
    }
    h.asks.retain(|p, _| members.contains(p));
    h.owed.retain(|p, _| members.contains(p));
    h.asked_ever.retain(|p| members.contains(p));
    if h.peers.is_empty() {
        h.sent.clear();
    }
    h.members = Some(members);
}

fn next_send_id() -> u32 {
    HOST.lock()
        .ok()
        .and_then(|mut h| {
            h.as_mut().map(|h| {
                h.send_id = h.send_id.wrapping_add(1);
                h.send_id
            })
        })
        .unwrap_or(0)
}

fn send_groups(id: u32, groups: &[(u32, [u8; GROUP_BYTES])]) {
    for chunk in wm::encode(groups) {
        crate::progress::report(KIND_MIRROR_IS, id, chunk);
    }
}

/// A mirror message (flag_sync's progress match).
pub(crate) fn on_progress(e: &crate::progress::ProgressEvent, lobby: Option<LobbyState>) {
    if !crate::solo_rules::live_world_mirror() {
        return;
    }
    match (e.kind, lobby) {
        (KIND_MIRROR_ASK, Some(LobbyState::Host)) => host_asked(e),
        (KIND_MIRROR_IS, Some(LobbyState::Client)) => guest_answered(e),
        (KIND_PRESENCE, Some(LobbyState::Client)) => guest_presence(e),
        _ => {}
    }
}

fn host_asked(e: &crate::progress::ProgressEvent) {
    if crate::flag_sync::this_world_type() != 0 {
        return;
    }
    let Some((name, seq, part, parts, why, groups)) = wm::decode_ask(&e.who) else {
        log::warn!("world_mirror: an ask that does not read ({} bytes)", e.who.len());
        return;
    };
    let name = name.to_string();
    // The parts of one ask come together before the answer; the answer is owed until a frame can give it whole.
    let Ok(mut guard) = HOST.lock() else { return };
    let h = guard.get_or_insert_with(Host::default);
    let entry = h.asks.entry(e.from).or_insert_with(|| Parts { seq, parts, seen: HashSet::new(), groups: Vec::new(), why });
    if entry.seq != seq || entry.parts != parts {
        *entry = Parts { seq, parts, seen: HashSet::new(), groups: Vec::new(), why };
    }
    if entry.seen.insert(part) {
        entry.groups.extend(groups);
    }
    if entry.seen.len() != entry.parts {
        return;
    }
    let Some(p) = h.asks.remove(&e.from) else { return };
    let asked: Vec<u32> = p.groups.into_iter().filter(|g| answers(*g)).collect();
    let before = h.peers.get(&e.from).map(|(_, g)| g.clone()).unwrap_or_default();
    let mut groups = answer_groups(p.why, &asked, &before);
    h.peers.insert(e.from, (name.clone(), pushed_groups(&asked)));
    h.asked_ever.insert(e.from);
    // An answer still owed to this guest is given with this one.
    if let Some(owed) = h.owed.remove(&e.from) {
        groups.extend(owed.groups.into_iter().filter(|g| !groups.contains(g)).collect::<Vec<u32>>());
    }
    h.owed.insert(e.from, Owed { name, seq, groups, why: p.why });
}

/// Send an owed answer: the groups' bits, the end marker, and (presence_diff) the shown characters and assets. False
/// when a memory check was over the budget (nothing sent; asked again on a later frame).
fn answer(o: &Owed) -> bool {
    BUSY.store(false, Ordering::Relaxed);
    let Some(fm) = flag_man() else { return !BUSY.load(Ordering::Relaxed) };
    let mut read: Vec<(u32, [u8; GROUP_BYTES])> = o.groups.iter().filter_map(|g| host_read(fm, *g).map(|b| (*g, b))).collect();
    if BUSY.load(Ordering::Relaxed) {
        return false;
    }
    let missing = o.groups.len() - read.len();
    // A temporary group with nothing on says nothing (a guest takes only the ons): it is left out.
    read.retain(|(g, b)| !temp_flags::is_view_group(*g) || b.iter().any(|v| *v != 0));
    if let Ok(mut guard) = HOST.lock()
        && let Some(h) = guard.as_mut()
    {
        for (g, b) in read.iter().filter(|(g, _)| !temp_flags::is_view_group(*g)) {
            h.sent.insert(*g, *b);
        }
    }
    let id = next_send_id();
    send_groups(id, &read);
    crate::progress::report(KIND_MIRROR_IS, id, format!("done.{}.{}.{}", o.seq, read.len(), o.name));
    if crate::solo_rules::live_presence_diff() && o.groups.iter().any(|g| !temp_flags::is_view_group(*g)) {
        let shown: Vec<(Thing, u32, u32)> = crate::draw_watch::enables_now()
            .into_iter()
            .filter(|(_, _, on, _, block)| *on && wm::spot_group(*block).is_some_and(|g| o.groups.contains(&g)))
            .map(|(thing, entity, _, event, _)| (thing, entity, event))
            .collect();
        let chunks = wm::encode_presence(&shown);
        if chunks.is_empty() {
            crate::progress::report(KIND_PRESENCE, id, String::new());
        }
        for chunk in chunks {
            crate::progress::report(KIND_PRESENCE, id, chunk);
        }
    }
    if crate::door_watch::take_line(&LINES, LINE_MAX, "world_mirror: lines") {
        let tail = if missing > 0 { format!(" ({missing} group(s) not readable here)") } else { String::new() };
        log::info!("{}{tail}", sent_line(&read, &o.name, o.why.word()));
    }
    true
}

/// What the end marker of an answer to this guest's ask does (pure): `got` of the `sent` groups came whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ended {
    /// Every group came: the ask is answered.
    Whole,
    /// Some group's half never came: the ask stays open and is sent again ([`wm::ask_step`]).
    Missing(usize),
}

fn ended(sent: usize, got: usize) -> Ended {
    if got >= sent { Ended::Whole } else { Ended::Missing(sent - got) }
}

fn guest_answered(e: &crate::progress::ProgressEvent) {
    if e.who.starts_with("done.") {
        let Some((seq, sent, name)) = done_marker(&e.who) else { return };
        let mine = name == crate::flag_sync::own_name();
        let mut missing_line: Option<usize> = None;
        if let Ok(mut guard) = GUEST.lock()
            && let Some(g) = guard.as_mut()
        {
            g.answered = true;
            g.silent = 0;
            let got = g.joined_by_send.remove(&e.id).unwrap_or(0);
            if mine && let Some(arrival) = g.ask.as_ref().filter(|a| a.seq == seq).map(|a| a.arrival) {
                match ended(sent, got) {
                    Ended::Whole if arrival => g.ask = None,
                    Ended::Whole => {
                        g.ask = None;
                        g.first_answer = false;
                        if crate::solo_rules::live_presence_diff() {
                            g.diff_due = Some(Instant::now() + wm::DIFF_AFTER);
                        }
                    }
                    Ended::Missing(n) => missing_line = Some(n),
                }
            }
        }
        if let Some(n) = missing_line
            && crate::door_watch::take_line(&ASK_LINES, ASK_LINES_MAX, "world_mirror: asks")
        {
            log::info!("world_mirror: answer to ask {seq}: {n} of {sent} group(s) did not come whole - asking again");
        }
        return;
    }
    let Some((group, half, bytes)) = wm::decode_chunk(&e.who) else {
        log::warn!("world_mirror: a group half that does not read ({} bytes)", e.who.len());
        return;
    };
    let Ok(mut guard) = GUEST.lock() else { return };
    let Some(g) = guard.as_mut() else { return };
    g.answered = true;
    g.silent = 0;
    if g.halves.len() >= HALVES_MAX {
        g.halves.clear();
    }
    let slot = g.halves.entry((e.id, group)).or_insert([None, None]);
    slot[usize::from(half)] = Some(bytes);
    let whole = match (&slot[0], &slot[1]) {
        (Some(a), Some(b)) => wm::join_halves(a, b),
        _ => None,
    };
    let Some(bits) = whole else { return };
    g.halves.remove(&(e.id, group));
    if g.joined_by_send.len() >= JOINED_MAX && !g.joined_by_send.contains_key(&e.id) {
        g.joined_by_send.clear();
    }
    *g.joined_by_send.entry(e.id).or_insert(0) += 1;
    let first = g.first_answer && !temp_flags::is_view_group(group);
    g.pending.retain(|(p, _, _)| *p != group);
    if g.pending.len() >= PENDING_MAX {
        g.pending.remove(0);
    }
    g.pending.push((group, bits, first));
}

/// What one apply did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Applied {
    /// Done; `per_world`: the group was a per-world view here (its differing bits were looked at).
    Done { per_world: bool },
    /// A memory check was over the budget: nothing written, tried again on a later frame.
    Busy,
}

/// Write the host's bits of a group into this guest's view (the differing bits only), and log what it did.
fn apply_group(group: u32, host: &[u8; GROUP_BYTES], first: bool) -> Applied {
    BUSY.store(false, Ordering::Relaxed);
    // A map's temporary flags (spec 2026-12-28/03): only while the map is loaded here, and only the ons.
    let temp = temp_flags::is_view_group(group);
    if temp && !crate::temp_life::takes_group(group) {
        return Applied::Done { per_world: false };
    }
    let Some(fm) = flag_man() else {
        return if BUSY.load(Ordering::Relaxed) { Applied::Busy } else { Applied::Done { per_world: false } };
    };
    let m = mode(fm);
    let buffer = if m == 1 { view_buffer(fm, group) } else { Err(GroupSkip::NotMode1) };
    if BUSY.load(Ordering::Relaxed) {
        return Applied::Busy;
    }
    let buffer = match buffer {
        Ok(buffer) => buffer,
        Err(why) => {
            // Decision 4: the reason named, a few lines a load (build 24: 100 a session, "node missing or not per-world").
            if crate::door_watch::take_load_line(&SKIP_LOAD_LINES, crate::world_load::seq(), SKIP_LINES_PER_LOAD, "world_mirror: skipped groups")
            {
                log::info!("world_mirror: group {group} skipped - {} (flag mode {m})", why.word());
            }
            return Applied::Done { per_world: false };
        }
    };
    let mut here = [0u8; GROUP_BYTES];
    for (i, b) in here.iter_mut().enumerate() {
        *b = peek::<u8>(buffer + i);
    }
    let differs = wm::diff(host, &here);
    if first && crate::door_watch::take_line(&LINES, LINE_MAX, "world_mirror: lines") {
        let ids: Vec<u32> = differs.iter().map(|(i, _)| group * wm::GROUP_FLAGS + i).collect();
        log::info!(
            "world_mirror: first answer after the join - group {group}: the host has on {}; differs here {}",
            wm::ids_text(&wm::on_ids(group, host), 60),
            wm::ids_text(&ids, 60)
        );
    }
    if differs.is_empty() {
        return Applied::Done { per_world: true };
    }
    let (mut on, mut off) = (Vec::new(), Vec::new());
    let mut skipped: HashMap<Skip, u32> = HashMap::new();
    for (i, value) in differs.into_iter().filter(|(_, value)| *value || !temp) {
        let id = group * wm::GROUP_FLAGS + i;
        let verdict = wm::apply_ok(
            id,
            crate::flag_sync::own_script_set_since_load(id),
            crate::flag_sync::changed_here_within(id, wm::RECENT),
            crate::flag_sync::loot_or_shop(id),
            crate::flag_sync::mirror_kept(id),
            true,
            m,
        );
        match verdict {
            Ok(()) if crate::flag_sync::set_flag_quiet_view(id, value) => {
                if value {
                    on.push(id);
                } else {
                    off.push(id);
                }
            }
            Ok(()) => *skipped.entry(Skip::NotPerWorld).or_insert(0) += 1,
            Err(why) => *skipped.entry(why).or_insert(0) += 1,
        }
    }
    let n = |s: Skip| skipped.get(&s).copied().unwrap_or(0);
    if crate::door_watch::take_line(&LINES, LINE_MAX, "world_mirror: lines") {
        log::info!(
            "world_mirror: group {group} node per-world - on {} off {}; skipped own-script {}, recent {}, loot {}, kept {}, not-per-world {}",
            wm::ids_text(&on, 60),
            wm::ids_text(&off, 60),
            n(Skip::OwnScript),
            n(Skip::Recent),
            n(Skip::Loot),
            n(Skip::Kept),
            n(Skip::NotPerWorld)
        );
    }
    Applied::Done { per_world: true }
}

/// Ask the host for the temporary groups of maps that just loaded here (temp_life.rs; a guest, on its next frame).
pub(crate) fn arrive(groups: Vec<u32>) {
    if let Ok(mut guard) = GUEST.lock()
        && let Some(g) = guard.as_mut()
    {
        for group in groups {
            if !g.arrived.contains(&group) {
                g.arrived.push(group);
            }
        }
    }
}

/// What [`on_ids`] found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum OnIds {
    Ids(Vec<u32>),
    /// A memory check was over the budget: ask again on a later frame.
    Busy,
    /// No such group here, or it cannot be read.
    Unread,
}

/// The flags of a group that are on in this game now (temp_life.rs; game thread).
pub(crate) fn on_ids(group: u32) -> OnIds {
    BUSY.store(false, Ordering::Relaxed);
    let bits = flag_man().and_then(|fm| read_group(fm, group));
    match bits {
        Some(bits) => OnIds::Ids(wm::on_ids(group, &bits)),
        None if BUSY.load(Ordering::Relaxed) => OnIds::Busy,
        None => OnIds::Unread,
    }
}

fn guest_presence(e: &crate::progress::ProgressEvent) {
    let Some(records) = wm::decode_presence(&e.who) else {
        log::warn!("world_mirror: presence records that do not read ({} bytes)", e.who.len());
        return;
    };
    if let Ok(mut guard) = GUEST.lock()
        && let Some(g) = guard.as_mut()
    {
        if g.shown.0 != e.id {
            g.shown = (e.id, Vec::new());
        }
        g.shown.1.extend(records);
    }
}

/// 10 s after a mirror: each character or asset the host shows that this game hides, with its event and flag tests.
fn presence_diff() {
    if !crate::solo_rules::live_presence_diff() {
        return;
    }
    if !crate::draw_watch::characters_hooked() && !NO_CHR_SAID.swap(true, Ordering::Relaxed) {
        log::info!("presence_diff: the bank 2004 handler is not hooked here - characters are not compared, assets only");
    }
    let here: HashMap<(Thing, u32), (bool, u32)> =
        crate::draw_watch::enables_now().into_iter().map(|(t, n, on, ev, _)| ((t, n), (on, ev))).collect();
    let load = crate::world_load::seq();
    let named: Vec<(Thing, u32, u32, u32)> = {
        let Ok(mut guard) = GUEST.lock() else { return };
        let Some(g) = guard.as_mut() else { return };
        if g.diff_load != load {
            g.diff_load = load;
            g.diff_lines = 0;
            g.diff_named.clear();
        }
        let room = wm::DIFF_LINES_PER_LOAD.saturating_sub(g.diff_lines);
        let fresh: Vec<(Thing, u32, u32)> = g.shown.1.iter().copied().filter(|(t, n, _)| !g.diff_named.contains(&(*t, *n))).collect();
        let hidden = wm::hidden_here(&fresh, |t, n| here.get(&(t, n)).map(|v| v.0), room);
        g.diff_lines += hidden.len();
        hidden
            .into_iter()
            .map(|(t, n, ev)| {
                g.diff_named.insert((t, n));
                (t, n, ev, here.get(&(t, n)).map_or(0, |v| v.1))
            })
            .collect()
    };
    for (thing, entity, event, own_event) in named {
        let tests = crate::draw_watch::event_flags(event).or_else(|| crate::draw_watch::event_flags(own_event)).unwrap_or_default();
        log::info!(
            "presence_diff: {} {entity} shown by event {event} on the host, hidden here ({event}'s flags: {})",
            thing.word(),
            flags_text(&tests, crate::flag_sync::read_flag)
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_guest_asks_for_its_blocks_spot_groups_and_the_quest_blocks() {
        // Stormveil (two blocks), an overworld tile and a larger tile of the same area.
        let blocks = [0x0A00_0000, 0x0A01_0000, 0x3C2A_2400, 0x3C0A_0902, 0x0A00_0000];
        assert_eq!(wanted_groups(&blocks), vec![10009, 10019, 1_042_369, 3, 4]);
        assert_eq!(wanted_groups(&[]), vec![3, 4]);
    }

    #[test]
    fn the_host_answers_only_spot_quest_and_temporary_groups() {
        assert!(answers(3) && answers(4) && answers(10009) && answers(1_042_369));
        assert!(answers(10002) && answers(11105) && answers(1_042_362), "a map's temporary view groups");
        assert!(!answers(0) && !answers(9) && !answers(5) && !answers(71));
        assert!(!answers(10000) && !answers(10003) && !answers(10007), "nothing lasting, and not digit 3");
        assert_eq!(pushed_groups(&[10009, 10002, 10005, 3, 4]), vec![10009, 3, 4], "answered once, never pushed");
    }

    /// Spec 2026-12-28/03 decision 4: an arrival's ask repeats what the host pushes, takes an unanswered ask along, and
    /// alone never counts as the join's first answer.
    #[test]
    fn an_arrival_asks_at_once_and_loses_nothing() {
        assert_eq!(arrival_ask(None, &[10009, 3, 4], &[11102, 11105]), (vec![10009, 3, 4, 11102, 11105], Why::Blocks, true));
        assert_eq!(arrival_ask(None, &[], &[11102]), (vec![11102], Why::Blocks, true));
        let open = [10009, 3, 4];
        assert_eq!(arrival_ask(Some((&open, Why::Load, false)), &open, &[11102]), (vec![10009, 3, 4, 11102], Why::Load, false));
        let arrival = [10009, 11102];
        assert_eq!(arrival_ask(Some((&arrival, Why::Blocks, true)), &[10009], &[11102, 1_042_362]), (
            vec![10009, 11102, 1_042_362],
            Why::Blocks,
            true
        ));
        // The host: the temporary groups are always new, the pushed ones are not sent again.
        assert_eq!(answer_groups(Why::Blocks, &[10009, 3, 4, 11102], &[10009, 3, 4]), vec![11102]);
    }

    #[test]
    fn the_stronger_trigger_is_kept() {
        assert_eq!(stronger(Why::Blocks, Why::Load), Why::Load);
        assert_eq!(stronger(Why::Join, Why::Reset), Why::Join);
        assert_eq!(stronger(Why::Reset, Why::Blocks), Why::Reset);
    }

    #[test]
    fn an_events_flags_read_with_their_values() {
        let value = |f: u32| match f {
            3265 => Some(true),
            10_009_514 => Some(false),
            3266..=3268 => Some(false),
            _ => None,
        };
        assert_eq!(flags_text(&[(3265, 3268), (10_009_514, 10_009_514)], value), "3265-3268 (1 on), 10009514 off");
        assert_eq!(flags_text(&[(7, 7)], value), "7 ?");
        assert_eq!(flags_text(&[], value), "none read");
    }

    #[test]
    fn the_host_line_names_groups_and_on_bits() {
        let mut b = [0u8; GROUP_BYTES];
        b[514 / 8] |= 0x80 >> (514 % 8);
        assert_eq!(
            sent_line(&[(10009, b), (3, [0; GROUP_BYTES])], "Guest", "join"),
            "world_mirror: sent groups [10009, 3] (1 on) to Guest - join"
        );
    }

    #[test]
    fn the_answer_end_names_the_ask_and_the_asker() {
        assert_eq!(done_marker("done.7.12.Tar.nished"), Some((7, 12, "Tar.nished")));
        assert_eq!(done_marker("done.x.1.a"), None);
        assert_eq!(done_marker("done.7.x.a"), None);
        assert_eq!(done_marker("10009.0.00"), None);
    }

    /// Review fix: an end marker closes the ask only when every group it counts came whole; a lost half asks again.
    #[test]
    fn a_lost_half_keeps_the_ask_open() {
        assert_eq!(ended(4, 4), Ended::Whole);
        assert_eq!(ended(0, 0), Ended::Whole);
        assert_eq!(ended(4, 3), Ended::Missing(1));
        assert_eq!(ended(25, 0), Ended::Missing(25));
    }

    /// Review fix: a change of the guest's blocks is answered with its new groups only; the other triggers whole; never
    /// a group the host does not answer.
    #[test]
    fn a_blocks_ask_is_answered_with_the_new_groups_only() {
        let before = [10009, 3, 4];
        let asked = [10009, 10019, 3, 4, 71];
        assert_eq!(answer_groups(Why::Blocks, &asked, &before), vec![10019]);
        assert_eq!(answer_groups(Why::Load, &asked, &before), vec![10009, 10019, 3, 4]);
        assert_eq!(answer_groups(Why::Again, &asked, &before), vec![10009, 10019, 3, 4]);
        assert_eq!(answer_groups(Why::Blocks, &asked, &[]), vec![10009, 10019, 3, 4]);
    }

    /// Review fix: the host sends the mirror's kinds only while every other player asked at least once (an older build
    /// never asks and would log each chunk); an unread roster holds nothing back.
    #[test]
    fn answers_wait_for_every_player_to_have_asked() {
        let asked: HashSet<PeerId> = [7, 9].into_iter().collect();
        assert!(all_asked(None, &asked));
        assert!(all_asked(Some(&[7]), &asked));
        assert!(all_asked(Some(&[7, 9]), &asked));
        assert!(!all_asked(Some(&[7, 8]), &asked));
        assert!(all_asked(Some(&[]), &HashSet::new()));
    }

    /// Review fix: a guest whose host never answered asks again only at the join and loads.
    #[test]
    fn a_silent_host_is_asked_only_at_loads() {
        assert!(asks_for(Why::Blocks, 0) && asks_for(Why::Reset, 1));
        assert!(!asks_for(Why::Blocks, SILENT_ASKS) && !asks_for(Why::Reset, SILENT_ASKS));
        assert!(asks_for(Why::Load, SILENT_ASKS) && asks_for(Why::Join, SILENT_ASKS));
    }
}
