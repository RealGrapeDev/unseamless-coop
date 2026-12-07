//! Fork (2026-12-05): the multiplayer-only wall assets. Log only; nothing here changes the game
//! (docs/plans/2026-12-05/02-wall-and-door-probes.md, probe D; the fix it proves is 03-white-walls.md).
//!
//! Owner, build 19: "there was not a statue next to it, it wasn't one of the stonesword key fogwalls. It was on both
//! of our screens. It appeared to the fogwall that prevents multiplayer from exploring the map together."
//!
//! Static analysis of 2.7.2.0 (read-only):
//! - The geometry manager `CSWorldGeomManImp` (instance pointer at `0x143D70C38`) recomputes a multiplay mode byte at
//!   `+0x194` in its update `0x1406D8560`; on a change it walks its block map and pushes the mode to every loaded
//!   block (`0x1406A7170`, which stores it at the block's `+0x18E` and re-runs the enable decision of every asset in
//!   the block's array `[+0x3B0, +0x3B8)`).
//! - The block map is an ordered tree: its head node at `[manager+0x20]` (the head's left link is the first node),
//!   nodes with left `+0`, parent `+8`, right `+0x10`, an is-nil byte at `+0x19`, a u32 sort key at `+0x20` (the
//!   lookup `0x1406D0B30`, run by the same caller `0x1406D44F0` on the same manager, compares it) and the block at
//!   `+0x28`.
//! - An asset whose geometry param row has `isCreateMultiPlayOnly` carries `1` at `+0x19C` (the builder `0x1406C6120`
//!   works on the asset's `+0x18` part and sets its `+0x184`); the enable decision `0x1406CAF30` turns it off while
//!   its block (`[asset+0x10]`) has mode 0. Its geometry id is at `+0x28` (the builder's `+0x10`, taken modulo
//!   1 000 000 for the param row).
//! - The local player's `+0x1CA` bit `0x04` is set by `0x1403FBF00` from a `CSMultiForbiddenRegion` (MSB region type
//!   47); what reads it is not known.
//!
//! Cost (review of 2026-12-05): each frame reads the manager pointer from the exe's image (always mapped), checks the
//! manager once per load and pointer (door_watch::Known), and reads one byte of it and one of the SDK's live player:
//! no memory question per frame. The block walk is spread over frames: every page it reads is checked once per walk,
//! the OS is asked at most [`WALK_ASKS_PER_FRAME`] time a frame and [`WALK_ASKS_MAX`] times a walk, and a frame spends
//! at most [`WALK_FRAME_TIME`] on it; a walk that runs out says so.
//!
//! Live switch `wall_watch`.

use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU8, AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::door_watch::{Known, take_line};

/// `CSWorldGeomManImp`'s instance pointer.
const GEOM_MAN_OFFSET: usize = 0x1_43d7_0c38 - 0x1_4000_0000;
/// Fields (static, above).
const MODE_FIELD: usize = 0x194;
const MAP_HEAD_FIELD: usize = 0x20;
const BLOCK_MODE_FIELD: usize = 0x18e;
const BLOCK_ASSETS_FIELD: usize = 0x3b0;
const ASSET_MULTIPLAY_ONLY_FIELD: usize = 0x19c;
const ASSET_GEOMETRY_ID_FIELD: usize = 0x28;
const PLAYER_FORBIDDEN_FIELD: usize = 0x1ca;
const PLAYER_FORBIDDEN_BIT: u8 = 0x04;

/// Walk limits: blocks, assets per block, names listed per block, steps of one tree move.
const BLOCKS_MAX: usize = 64;
const ASSETS_MAX: usize = 4096;
const NAMES_MAX: usize = 8;
const TREE_STEPS_MAX: usize = 64;
/// Walks start at most this often (a mode change to 1 or a load end within it waits for it).
const WALK_GAP: Duration = Duration::from_secs(2);
/// A walk's budget: OS memory questions per frame and per walk, time per frame, frames per walk.
const WALK_ASKS_PER_FRAME: u32 = 1;
const WALK_ASKS_MAX: u32 = 32;
const WALK_FRAME_TIME: Duration = Duration::from_millis(1);
const WALK_FRAMES_MAX: u32 = 300;
const PAGE_SHIFT: u32 = 12;

/// Lines per session, by kind (each kind writes one cap line when it runs out: door_watch::take_line).
const MODE_LOG_MAX: u32 = 200;
const FLAG_LOG_MAX: u32 = 200;
const BLOCK_LOG_MAX: u32 = 300;

static MODE_LOGS: AtomicU32 = AtomicU32::new(0);
static FLAG_LOGS: AtomicU32 = AtomicU32::new(0);
static BLOCK_LOGS: AtomicU32 = AtomicU32::new(0);
/// Last mode and flag seen (u8::MAX: none yet).
static LAST_MODE: AtomicU8 = AtomicU8::new(u8::MAX);
static LAST_FLAG: AtomicU8 = AtomicU8::new(u8::MAX);
static WALK_LOAD: AtomicU32 = AtomicU32::new(u32::MAX);
static BASE: AtomicUsize = AtomicUsize::new(0);
/// The manager pointer, checked once per load and pointer.
static KNOWN: Mutex<Known<1>> = Mutex::new(Known::new());
static WALKS: Mutex<Walks> = Mutex::new(Walks { job: None, pending: None, last_start: None });

pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    log::info!("wall_watch: ready (the asset manager at {:#x} -> +{MODE_FIELD:#x}; read once per frame)", base + GEOM_MAN_OFFSET);
}

/// What the walk reads; the game's memory in the mod, a fake map in the tests.
trait Memory {
    fn word(&self, addr: usize) -> Option<u64>;
    fn byte(&self, addr: usize) -> Option<u8>;
    fn dword(&self, addr: usize) -> Option<u32>;
    /// Whether `len` bytes at `addr` can be read (one question for an array).
    fn range(&self, addr: usize, len: usize) -> bool;
    /// Whether a read this frame was put off (the frame's budget of OS questions is spent): the walk stops for this
    /// frame and reads the same block again in the next one.
    fn deferred(&self) -> bool {
        false
    }
}

/// The page checks of one walk: pages found readable (or not) in it ask nobody again, an address the OS reported in
/// the last second (door_watch's kept regions) asks nobody, and the OS is asked at most [`WALK_ASKS_PER_FRAME`] time a
/// frame (then the read is put off to the next frame) and [`WALK_ASKS_MAX`] times a walk (then the read is refused and
/// the walk is cut short).
#[derive(Default)]
struct PageCheck {
    good: HashSet<usize>,
    bad: HashSet<usize>,
    asks_frame: u32,
    asks: u32,
    deferred: bool,
    cut: bool,
}

impl PageCheck {
    fn new_frame(&mut self) {
        self.asks_frame = 0;
        self.deferred = false;
    }

    /// Whether `len` bytes at `addr` can be read (pure apart from `cached`, which never asks the OS, and `ask`, one OS
    /// question).
    fn check(&mut self, addr: usize, len: usize, cached: impl FnOnce(usize, usize) -> bool, ask: impl FnOnce(usize, usize) -> bool) -> bool {
        if addr < 0x10000 || len == 0 {
            return false;
        }
        let Some(last) = addr.checked_add(len - 1) else { return false };
        let (first_page, last_page) = (addr >> PAGE_SHIFT, last >> PAGE_SHIFT);
        if (first_page..=last_page).all(|p| self.good.contains(&p)) {
            return true;
        }
        if first_page == last_page && self.bad.contains(&first_page) {
            return false;
        }
        if self.deferred {
            return false;
        }
        let ok = if cached(addr, len) {
            true
        } else if self.asks >= WALK_ASKS_MAX {
            self.cut = true;
            return false;
        } else if self.asks_frame >= WALK_ASKS_PER_FRAME {
            self.deferred = true;
            return false;
        } else {
            self.asks += 1;
            self.asks_frame += 1;
            ask(addr, len)
        };
        if ok {
            self.good.extend(first_page..=last_page);
        } else if first_page == last_page {
            self.bad.insert(first_page);
        }
        ok
    }
}

/// The game's memory for one walk frame: every read behind the walk's page checks.
struct GameWalk<'a> {
    pages: RefCell<&'a mut PageCheck>,
}

impl GameWalk<'_> {
    fn read(&self, addr: usize, len: usize) -> bool {
        self.pages.borrow_mut().check(addr, len, crate::door_watch::readable_cached, crate::door_watch::readable_always)
    }
}

impl Memory for GameWalk<'_> {
    fn word(&self, addr: usize) -> Option<u64> {
        self.read(addr, 8).then(|| peek::<u64>(addr))
    }
    fn byte(&self, addr: usize) -> Option<u8> {
        self.read(addr, 1).then(|| peek::<u8>(addr))
    }
    fn dword(&self, addr: usize) -> Option<u32> {
        self.read(addr, 4).then(|| peek::<u32>(addr))
    }
    fn range(&self, addr: usize, len: usize) -> bool {
        self.read(addr, len)
    }
    fn deferred(&self) -> bool {
        self.pages.borrow().deferred
    }
}

fn peek<T: Copy + Default>(addr: usize) -> T {
    if addr < 0x10000 {
        return T::default();
    }
    // SAFETY: callers pass the exe's own statics, fields of live game objects, or ranges checked by
    // `door_watch::readable` (through the walk's page checks).
    unsafe { (addr as *const T).read_volatile() }
}

/// One loaded block as the walk saw it.
#[derive(Clone, Debug, Default, PartialEq)]
struct BlockSeen {
    key: u32,
    block: usize,
    mode: u8,
    assets: usize,
    multiplay_only: usize,
    /// Geometry ids of up to [`NAMES_MAX`] multiplayer-only assets.
    ids: Vec<u32>,
}

/// A tree node's is-nil byte (a node that cannot be read counts as nil, which ends the walk).
fn is_nil(mem: &impl Memory, node: usize) -> bool {
    node < 0x10000 || mem.byte(node + 0x19).is_none_or(|b| b != 0)
}

/// The in-order successor of `node` (the game's own walk in `0x1406D8560`), None when it cannot be read.
fn next_node(mem: &impl Memory, node: usize) -> Option<usize> {
    let right = mem.word(node + 0x10)? as usize;
    if !is_nil(mem, right) {
        let mut n = right;
        for _ in 0..TREE_STEPS_MAX {
            let left = mem.word(n)? as usize;
            if is_nil(mem, left) {
                return Some(n);
            }
            n = left;
        }
        return None;
    }
    let mut child = node;
    let mut parent = mem.word(node + 8)? as usize;
    for _ in 0..TREE_STEPS_MAX {
        if is_nil(mem, parent) || mem.word(parent + 0x10)? as usize != child {
            return Some(parent);
        }
        child = parent;
        parent = mem.word(parent + 8)? as usize;
    }
    None
}

/// The manager's loaded blocks in map order, `(key, block object)`, at most [`BLOCKS_MAX`].
fn block_list(mem: &impl Memory, manager: usize) -> Vec<(u32, usize)> {
    let mut out = Vec::new();
    let Some(head) = mem.word(manager + MAP_HEAD_FIELD).map(|h| h as usize) else { return out };
    if head < 0x10000 {
        return out;
    }
    let Some(mut node) = mem.word(head).map(|n| n as usize) else { return out };
    while node != head && node >= 0x10000 && out.len() < BLOCKS_MAX && !mem.deferred() {
        let key = mem.dword(node + 0x20).unwrap_or(0);
        let block = mem.word(node + 0x28).unwrap_or(0) as usize;
        if block >= 0x10000 {
            out.push((key, block));
        }
        match next_node(mem, node) {
            Some(n) => node = n,
            None => break,
        }
    }
    out
}

/// One block's mode and its multiplayer-only assets.
fn read_block(mem: &impl Memory, key: u32, block: usize) -> BlockSeen {
    let mut seen = BlockSeen { key, block, mode: mem.byte(block + BLOCK_MODE_FIELD).unwrap_or(u8::MAX), ..BlockSeen::default() };
    let (Some(begin), Some(end)) = (mem.word(block + BLOCK_ASSETS_FIELD), mem.word(block + BLOCK_ASSETS_FIELD + 8)) else {
        return seen;
    };
    let (begin, end) = (begin as usize, end as usize);
    if begin < 0x10000 || end <= begin {
        return seen;
    }
    let count = ((end - begin) / 8).min(ASSETS_MAX);
    if !mem.range(begin, count * 8) {
        return seen;
    }
    seen.assets = count;
    for i in 0..count {
        let asset = mem.word(begin + i * 8).unwrap_or(0) as usize;
        if asset < 0x10000 || mem.byte(asset + ASSET_MULTIPLAY_ONLY_FIELD) != Some(1) {
            if mem.deferred() {
                return seen;
            }
            continue;
        }
        seen.multiplay_only += 1;
        if seen.ids.len() < NAMES_MAX {
            seen.ids.push(mem.dword(asset + ASSET_GEOMETRY_ID_FIELD).unwrap_or(0));
        }
    }
    seen
}

/// How far a walk got: its block list (read in its first frame) and the blocks read so far.
#[derive(Default)]
struct Progress {
    blocks: Option<Vec<(u32, usize)>>,
    next: usize,
    seen: Vec<BlockSeen>,
}

/// One frame of a walk: true when it is finished. A frame stops when `out_of_time` says so or a read is put off; the
/// block it was reading is read again (from its start) in the next frame, whose pages are known by then.
fn walk_step(mem: &impl Memory, manager: usize, p: &mut Progress, out_of_time: impl Fn() -> bool) -> bool {
    if p.blocks.is_none() {
        let list = block_list(mem, manager);
        if mem.deferred() {
            return false;
        }
        p.blocks = Some(list);
    }
    loop {
        let Some(&(key, block)) = p.blocks.as_ref().and_then(|b| b.get(p.next)) else { return true };
        if out_of_time() {
            return false;
        }
        let seen = read_block(mem, key, block);
        if mem.deferred() {
            return false;
        }
        p.seen.push(seen);
        p.next += 1;
    }
}

/// A whole walk in one go (the tests' fake memory never puts a read off).
#[cfg(test)]
fn walk(mem: &impl Memory, manager: usize) -> Vec<BlockSeen> {
    let mut p = Progress::default();
    assert!(walk_step(mem, manager, &mut p, || false));
    p.seen
}

/// A walk in progress.
struct Job {
    load: u32,
    manager: usize,
    reason: &'static str,
    pages: PageCheck,
    progress: Progress,
    frames: u32,
}

/// The walks: the one running, one waiting (its reason), and when the last one started.
struct Walks {
    job: Option<Job>,
    pending: Option<&'static str>,
    last_start: Option<Instant>,
}

/// Whether a waiting walk may start (pure): none started yet, or the last one [`WALK_GAP`] ago.
fn walk_due(last_start: Option<Instant>, now: Instant) -> bool {
    last_start.is_none_or(|t| now.saturating_duration_since(t) >= WALK_GAP)
}

/// A geometry id as its asset name (pure): `99_500` -> `AEG099_500` (taken modulo 1 000 000, as the param lookup).
fn aeg_name(id: u32) -> String {
    let row = id % 1_000_000;
    format!("AEG{:03}_{:03}", row / 1000, row % 1000)
}

/// Whether the mode changed (pure); keeps the new value. The first read is a change from "none".
fn mode_changed(last: &AtomicU8, now: u8) -> Option<u8> {
    let old = last.swap(now, Ordering::Relaxed);
    (old != now).then_some(old)
}

fn mode_text(m: u8) -> String {
    if m == u8::MAX { "none".to_string() } else { m.to_string() }
}

/// The live switch of 03's fix (solo_feel.rs, docs/plans/2026-12-05/03-white-walls.md): with it on, the mode should
/// stay 0 with two players.
fn walls_switch_text() -> &'static str {
    switch_text(crate::solo_rules::live_no_multiplay_walls())
}

/// A switch's position as the mode line writes it (pure).
fn switch_text(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

/// Every frame on the game thread: one byte of the manager, one of the player; a walk step while one runs.
pub fn tick() {
    if !crate::solo_rules::live_wall_watch() {
        return;
    }
    let _ = std::panic::catch_unwind(frame);
}

/// This game's player while it is active: (ChrIns address, block, position).
fn active_player() -> Option<(usize, u32, (f32, f32, f32))> {
    crate::sdk::with_instance::<eldenring::cs::WorldChrMan, _>(|w| {
        use fromsoftware_shared::Subclass;
        let p = w.main_player.as_ref()?;
        let chr = p.superclass();
        if !chr.chr_flags1c8.is_active() {
            return None;
        }
        let pos = chr.modules.physics.position;
        Some((p.as_ptr() as usize, i32::from(p.current_block_id) as u32, (pos.0, pos.1, pos.2)))
    })
    .flatten()
}

fn frame() {
    let base = BASE.load(Ordering::Relaxed);
    if base == 0 {
        return;
    }
    let load = crate::world_load::seq();
    // The instance pointer lives in the exe's image (always mapped); the manager is checked once per load and pointer.
    let manager = peek::<usize>(base + GEOM_MAN_OFFSET);
    let manager_ok = KNOWN.try_lock().is_ok_and(|mut k| k.check(0, manager, MODE_FIELD + 1, load, crate::door_watch::readable));
    let player = active_player();
    if manager_ok {
        let mode = peek::<u8>(manager + MODE_FIELD);
        let changed = mode_changed(&LAST_MODE, mode);
        if let Some(old) = changed
            && take_line(&MODE_LOGS, MODE_LOG_MAX, "wall_watch: multiplay mode")
        {
            let session = crate::sdk::with_instance::<eldenring::cs::CSSessionManager, _>(|s| {
                (crate::session::read(s).lobby_state, peek::<u32>(s as *const eldenring::cs::CSSessionManager as usize + 0x10))
            });
            let (lobby, protocol) = match session {
                Some((lobby, protocol)) => (format!("{lobby:?}"), protocol.to_string()),
                None => ("?".to_string(), "?".to_string()),
            };
            log::info!(
                "wall_watch: L{load} multiplay mode {} -> {mode} (players {}, lobby {lobby}, protocol {protocol}, live switch no_multiplay_walls {})",
                mode_text(old),
                crate::show_players::others_here() + 1,
                walls_switch_text()
            );
        }
        let load_end = WALK_LOAD.swap(load, Ordering::Relaxed) != load;
        let mode_up = changed.is_some() && mode == 1;
        if (mode_up || load_end)
            && let Ok(mut walks) = WALKS.try_lock()
        {
            // A mode change to 1 names the walk over a load end; either waits for the gap.
            if mode_up || walks.pending.is_none() {
                walks.pending = Some(if mode_up { "mode went to 1" } else { "load end" });
            }
        }
    }
    if let Some((chr, block, pos)) = player {
        forbidden_flag(load, chr, block, pos);
    }
    walk_frame(load, manager, manager_ok, player.is_some());
}

/// The local player's multiplayer-forbidden-region flag, on a change (`chr` is the SDK's live, active player).
fn forbidden_flag(load: u32, chr: usize, block: u32, (x, y, z): (f32, f32, f32)) {
    let flag = u8::from(peek::<u8>(chr + PLAYER_FORBIDDEN_FIELD) & PLAYER_FORBIDDEN_BIT != 0);
    if mode_changed(&LAST_FLAG, flag).is_some() && take_line(&FLAG_LOGS, FLAG_LOG_MAX, "wall_watch: forbidden flag") {
        log::info!("wall_watch: L{load} this player's multiplayer-forbidden flag {flag} at block {block:#x} pos ({x:.1}, {y:.1}, {z:.1})");
    }
}

/// Start a waiting walk (once the gap has passed, with the player active), run one frame of the walk in progress, and
/// write its lines when it ends. A load that begins, or another manager, drops the walk.
fn walk_frame(load: u32, manager: usize, manager_ok: bool, active: bool) {
    let Ok(mut walks) = WALKS.try_lock() else { return };
    let now = Instant::now();
    if walks.job.is_none()
        && active
        && manager_ok
        && walk_due(walks.last_start, now)
        && let Some(reason) = walks.pending.take()
    {
        walks.last_start = Some(now);
        walks.job = Some(Job { load, manager, reason, pages: PageCheck::default(), progress: Progress::default(), frames: 0 });
    }
    let Some(job) = walks.job.as_mut() else { return };
    if job.load != load || job.manager != manager || !manager_ok {
        let (reason, done, total) = (job.reason, job.progress.next, job.progress.blocks.as_ref().map_or(0, Vec::len));
        walks.job = None;
        drop(walks);
        if take_line(&BLOCK_LOGS, BLOCK_LOG_MAX, "wall_watch: block walks") {
            log::info!("wall_watch: L{load} walk ({reason}) dropped after {done} of {total} blocks: a load began or the manager changed");
        }
        return;
    }
    if !active {
        return;
    }
    job.frames += 1;
    job.pages.new_frame();
    let start = Instant::now();
    let done = {
        let mem = GameWalk { pages: RefCell::new(&mut job.pages) };
        walk_step(&mem, manager, &mut job.progress, || start.elapsed() >= WALK_FRAME_TIME)
    };
    if !done && job.frames < WALK_FRAMES_MAX {
        return;
    }
    let Some(job) = walks.job.take() else { return };
    drop(walks);
    log_walk(&job, done);
}

/// The walk's lines: one summary, and one per block with a multiplayer-only asset.
fn log_walk(job: &Job, finished: bool) {
    let load = job.load;
    let blocks = &job.progress.seen;
    let total = job.progress.blocks.as_ref().map_or(0, Vec::len);
    let with_walls = blocks.iter().filter(|b| b.multiplay_only > 0).count();
    let cut = if !finished {
        format!("; cut short: not finished in {WALK_FRAMES_MAX} frames, {} of {total} blocks read", blocks.len())
    } else if job.pages.cut {
        format!("; cut short: the walk's {WALK_ASKS_MAX} memory questions ran out, some blocks or assets were not read")
    } else {
        String::new()
    };
    if take_line(&BLOCK_LOGS, BLOCK_LOG_MAX, "wall_watch: block walks") {
        log::info!(
            "wall_watch: L{load} walk ({}): {} loaded blocks, modes {:?}, {with_walls} with multiplayer-only assets ({} frames, {} memory questions){cut}",
            job.reason,
            blocks.len(),
            blocks.iter().map(|b| b.mode).collect::<Vec<_>>(),
            job.frames,
            job.pages.asks
        );
    }
    for b in blocks.iter().filter(|b| b.multiplay_only > 0) {
        if !take_line(&BLOCK_LOGS, BLOCK_LOG_MAX, "wall_watch: block walks") {
            break;
        }
        let names: Vec<String> = b.ids.iter().map(|id| aeg_name(*id)).collect();
        log::info!(
            "wall_watch: L{load} block key {:#x} (block object {:#x}) mode {}: {} multiplayer-only asset(s) of {}: {}",
            b.key,
            b.block,
            b.mode,
            b.multiplay_only,
            b.assets,
            names.join(", ")
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::collections::HashMap;

    /// The mode line names 03's switch as it stands (the fix is built: no "not built yet").
    #[test]
    fn the_mode_line_names_the_wall_switch_position() {
        assert_eq!(switch_text(true), "on");
        assert_eq!(switch_text(false), "off");
        assert_eq!(walls_switch_text(), "on");
    }

    /// A fake memory: 8-byte words and single bytes at addresses.
    #[derive(Default)]
    struct Fake {
        words: HashMap<usize, u64>,
        bytes: HashMap<usize, u8>,
        dwords: HashMap<usize, u32>,
    }

    impl Memory for Fake {
        fn word(&self, addr: usize) -> Option<u64> {
            self.words.get(&addr).copied()
        }
        fn byte(&self, addr: usize) -> Option<u8> {
            self.bytes.get(&addr).copied()
        }
        fn dword(&self, addr: usize) -> Option<u32> {
            self.dwords.get(&addr).copied()
        }
        fn range(&self, addr: usize, len: usize) -> bool {
            (0..len / 8).all(|i| self.words.contains_key(&(addr + i * 8)))
        }
    }

    /// The fake behind the walk's page checks, as in the game: nothing is cached, every new page is one OS question.
    struct Budgeted<'a> {
        fake: &'a Fake,
        pages: RefCell<PageCheck>,
        asked: Cell<u32>,
    }

    impl Budgeted<'_> {
        fn read(&self, addr: usize, len: usize) -> bool {
            self.pages.borrow_mut().check(addr, len, |_, _| false, |_, _| {
                self.asked.set(self.asked.get() + 1);
                true
            })
        }
    }

    impl Memory for Budgeted<'_> {
        fn word(&self, addr: usize) -> Option<u64> {
            self.read(addr, 8).then(|| self.fake.word(addr)).flatten()
        }
        fn byte(&self, addr: usize) -> Option<u8> {
            self.read(addr, 1).then(|| self.fake.byte(addr)).flatten()
        }
        fn dword(&self, addr: usize) -> Option<u32> {
            self.read(addr, 4).then(|| self.fake.dword(addr)).flatten()
        }
        fn range(&self, addr: usize, len: usize) -> bool {
            self.read(addr, len) && self.fake.range(addr, len)
        }
        fn deferred(&self) -> bool {
            self.pages.borrow().deferred
        }
    }

    const MANAGER: usize = 0x10_0000;
    const HEAD: usize = 0x20_0000;

    /// A chain of `n` nodes as a right-leaning tree (each node the right child of the one before), each with one
    /// block of `assets` assets, every third asset multiplayer-only.
    fn fake(n: usize, assets: usize) -> Fake {
        let mut m = Fake::default();
        m.words.insert(MANAGER + MAP_HEAD_FIELD, HEAD as u64);
        m.bytes.insert(HEAD + 0x19, 1);
        let node = |i: usize| 0x30_0000 + i * 0x100;
        m.words.insert(HEAD, node(0) as u64);
        for i in 0..n {
            let at = node(i);
            m.bytes.insert(at + 0x19, 0);
            m.words.insert(at, HEAD as u64);
            m.words.insert(at + 8, if i == 0 { HEAD } else { node(i - 1) } as u64);
            m.words.insert(at + 0x10, if i + 1 < n { node(i + 1) } else { HEAD } as u64);
            m.dwords.insert(at + 0x20, 0x1200_0000 + i as u32);
            let block = 0x100_0000 + i * 0x10_0000;
            m.words.insert(at + 0x28, block as u64);
            m.bytes.insert(block + BLOCK_MODE_FIELD, 1);
            let array = block + 0x8_0000;
            m.words.insert(block + BLOCK_ASSETS_FIELD, array as u64);
            m.words.insert(block + BLOCK_ASSETS_FIELD + 8, (array + assets * 8) as u64);
            for a in 0..assets {
                let asset = 0x4000_0000 + i * 0x100_0000 + a * 0x200;
                m.words.insert(array + a * 8, asset as u64);
                m.bytes.insert(asset + ASSET_MULTIPLAY_ONLY_FIELD, u8::from(a % 3 == 0));
                m.dwords.insert(asset + ASSET_GEOMETRY_ID_FIELD, 99_500 + a as u32);
            }
        }
        m
    }

    #[test]
    fn the_block_walk_stops_at_64_blocks_and_4096_assets() {
        // A small map: every block, in order, with its multiplayer-only assets.
        let small = walk(&fake(3, 6), MANAGER);
        assert_eq!(small.len(), 3);
        assert_eq!(small.iter().map(|b| b.key).collect::<Vec<_>>(), [0x1200_0000, 0x1200_0001, 0x1200_0002]);
        assert_eq!(small[0].assets, 6);
        assert_eq!(small[0].multiplay_only, 2);
        assert_eq!(small[0].ids, [99_500, 99_503]);
        assert_eq!(small[0].mode, 1);
        // 70 blocks: 64 read.
        assert_eq!(walk(&fake(70, 1), MANAGER).len(), BLOCKS_MAX);
        // 5000 assets: 4096 read, 8 names listed.
        let big = walk(&fake(1, 5000), MANAGER);
        assert_eq!(big[0].assets, ASSETS_MAX);
        assert_eq!(big[0].multiplay_only, ASSETS_MAX.div_ceil(3));
        assert_eq!(big[0].ids.len(), NAMES_MAX);
        // Nothing readable: nothing walked.
        assert!(walk(&Fake::default(), MANAGER).is_empty());
    }

    #[test]
    fn a_balanced_tree_is_walked_in_order() {
        // root 2 with children 1 and 3: head -> left 1, parent root.
        let mut m = Fake::default();
        let (n1, n2, n3) = (0x30_0100, 0x30_0200, 0x30_0300);
        m.words.insert(MANAGER + MAP_HEAD_FIELD, HEAD as u64);
        m.bytes.insert(HEAD + 0x19, 1);
        m.words.insert(HEAD, n1 as u64);
        for (node, left, parent, right, key) in [(n1, HEAD, n2, HEAD, 1u32), (n2, n1, HEAD, n3, 2), (n3, HEAD, n2, HEAD, 3)] {
            m.bytes.insert(node + 0x19, 0);
            m.words.insert(node, left as u64);
            m.words.insert(node + 8, parent as u64);
            m.words.insert(node + 0x10, right as u64);
            m.dwords.insert(node + 0x20, key);
            m.words.insert(node + 0x28, 0x100_0000 + key as u64 * 0x1000);
        }
        let keys: Vec<u32> = walk(&m, MANAGER).iter().map(|b| b.key).collect();
        assert_eq!(keys, [1, 2, 3]);
    }

    /// A page known in the walk asks nobody, a cached region costs no question, the frame's one question puts the next
    /// one off, the walk's budget cuts it, and a refused page is not asked again.
    #[test]
    fn the_walks_page_checks_keep_to_their_budget() {
        let mut pages = PageCheck::default();
        let mut asked = 0;
        assert!(pages.check(0x5000_0010, 8, |_, _| false, |_, _| {
            asked += 1;
            true
        }));
        assert!(pages.check(0x5000_0ff0, 16, |_, _| false, |_, _| panic!("a known page")));
        assert!(pages.check(0x6000_0000, 8, |_, _| true, |_, _| panic!("a cached region")));
        assert!(!pages.check(0x7000_0000, 8, |_, _| false, |_, _| panic!("the frame's budget is spent")));
        assert!(pages.deferred && !pages.cut);
        assert_eq!(asked, 1);
        pages.new_frame();
        assert!(!pages.check(0x7000_0000, 8, |_, _| false, |_, _| false));
        pages.new_frame();
        assert!(!pages.check(0x7000_0008, 8, |_, _| false, |_, _| panic!("a refused page")));
        assert!(!pages.deferred);
        // The walk's budget: refused, not put off.
        pages.asks = WALK_ASKS_MAX;
        assert!(!pages.check(0x8000_0000, 8, |_, _| false, |_, _| panic!("over the walk's budget")));
        assert!(pages.cut && !pages.deferred);
        // Null and empty reads never ask.
        assert!(!pages.check(0, 8, |_, _| panic!(), |_, _| panic!()));
        assert!(!pages.check(0x5000_0000, 0, |_, _| panic!(), |_, _| panic!()));
    }

    /// Over the game's budget (one OS question a frame) a walk takes several frames and reads the same blocks as a walk
    /// in one go; a walk whose question budget runs out ends cut short, never stuck.
    #[test]
    fn a_walk_asks_once_per_frame_and_resumes() {
        let memory = fake(3, 6);
        let mem = Budgeted { fake: &memory, pages: RefCell::new(PageCheck::default()), asked: Cell::new(0) };
        let mut p = Progress::default();
        let mut frames = 0;
        loop {
            frames += 1;
            assert!(frames < 100, "the walk never finished");
            mem.pages.borrow_mut().new_frame();
            let before = mem.asked.get();
            let done = walk_step(&mem, MANAGER, &mut p, || false);
            assert!(mem.asked.get() - before <= WALK_ASKS_PER_FRAME, "frame {frames}");
            if done {
                break;
            }
        }
        assert!(frames > 1);
        assert!(!mem.pages.borrow().cut);
        assert_eq!(p.seen, walk(&memory, MANAGER));
        // Two questions left in the walk: it ends, cut short, with what it could read.
        let mem = Budgeted { fake: &memory, pages: RefCell::new(PageCheck { asks: WALK_ASKS_MAX - 2, ..PageCheck::default() }), asked: Cell::new(0) };
        let mut p = Progress::default();
        let mut frames = 0;
        loop {
            frames += 1;
            assert!(frames < 100, "the cut walk never finished");
            mem.pages.borrow_mut().new_frame();
            if walk_step(&mem, MANAGER, &mut p, || false) {
                break;
            }
        }
        assert!(mem.pages.borrow().cut);
        assert_eq!(mem.asked.get(), 2);
        assert!(p.seen.iter().all(|b| b.multiplay_only == 0));
        // Out of time before a block: nothing read this frame, the next frame goes on.
        let mut p = Progress::default();
        assert!(!walk_step(&memory, MANAGER, &mut p, || true));
        assert_eq!(p.blocks.as_ref().map(Vec::len), Some(3));
        assert!(p.seen.is_empty());
        assert!(walk_step(&memory, MANAGER, &mut p, || false));
        assert_eq!(p.seen.len(), 3);
    }

    #[test]
    fn walks_start_at_most_every_gap() {
        let t = Instant::now();
        assert!(walk_due(None, t));
        assert!(!walk_due(Some(t), t + Duration::from_millis(1999)));
        assert!(walk_due(Some(t), t + WALK_GAP));
    }

    #[test]
    fn a_mode_change_is_logged_once() {
        let last = AtomicU8::new(u8::MAX);
        assert_eq!(mode_changed(&last, 0), Some(u8::MAX));
        assert_eq!(mode_changed(&last, 0), None);
        assert_eq!(mode_changed(&last, 1), Some(0));
        assert_eq!(mode_changed(&last, 1), None);
        assert_eq!(mode_changed(&last, 0), Some(1));
        assert_eq!(mode_text(u8::MAX), "none");
    }

    #[test]
    fn a_geometry_id_prints_as_an_aeg_name() {
        assert_eq!(aeg_name(99_500), "AEG099_500");
        assert_eq!(aeg_name(10_099_500), "AEG099_500");
        assert_eq!(aeg_name(241), "AEG000_241");
        assert_eq!(aeg_name(270_001), "AEG270_001");
    }
}
