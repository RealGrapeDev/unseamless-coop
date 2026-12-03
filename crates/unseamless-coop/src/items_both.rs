//! Fork (2026-12-02): unique items and rewards go to both players. Owner's rule 1: "A unique item should go to both
//! players ... It should be as if you are playing a single player game, with another person also playing a single
//! player, but together." Each character keeps a ledger of what it already took (solo play too), so nobody ends up
//! with two or none. Static analysis of 2.7.2.0 (docs/PORT-2.7.2.0.md item 62):
//!
//! - a map pickup is `0x14055CD10(MapItemMan, item handle)`: the handle's node (`0x1405645D0`, deepest child `+0x10`,
//!   then siblings `+0x18`) carries `getItemFlagId` at `+0x28`; on a guest in another's world the pickup sets no flag
//!   (`0x140562080` skips it for lobby 6 and world type != 0), so it is caught here, for host and guest alike;
//! - an event script's reward is the lot award `0x140564170` from EMEVD 2003:4 (return `0x14056DFED`);
//! - a copy is the same lot awarded on the other game (flag_sync `award_lot`, the guest rolling as a single player),
//!   which sets the lot's flags itself; on a guest those flags also go to its own world's queue.
//!
//! 2026-12-03 (test 1, owner): "The guest picking up an item picked it up for the host. It should be: the guest picks it
//! up, and the host can also pick it up." Live switch `own_pickups` (on): map treasures are no longer copied; each player
//! picks up its own (the ledger still refuses a second copy of the same treasure for one character). Event rewards are
//! still copied. Live switch `quiet_items` (on): a copy arrives with only the game's own item popup.
//!
//! Ledger: `unseamless-coop/ledger/<character>.txt`, one flag per line: every item-lot flag this character's game sets
//! (flag_sync's setter hook), the copies it got, and at each own-world load every treasure flag already on there.

use std::collections::HashSet;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use eldenring::cs::{CSSessionManager, LobbyState};
use ilhook::x64::{CallbackOption, HookFlags, Registers, hook_closure_retn};

/// Progress kind: this player picked up a unique map treasure (`id` = its `getItemFlagId`).
pub const KIND_TREASURE: u8 = 21;
/// Progress kind: an event script gave this player an item lot (`id` = the lot): boss and event rewards.
pub const KIND_EVENT_LOT: u8 = 22;

const PICKUP_OFFSET: usize = 0x1_4055_cd10 - 0x1_4000_0000;
const PICKUP_PROLOGUE: [u8; 17] =
    [0x48, 0x8B, 0xC4, 0x55, 0x41, 0x54, 0x41, 0x55, 0x41, 0x56, 0x41, 0x57, 0x48, 0x8D, 0x6C, 0x24, 0x80];
const FIND_NODE_OFFSET: usize = 0x1_4056_45d0 - 0x1_4000_0000;
const FIND_NODE_PROLOGUE: [u8; 16] =
    [0x48, 0x89, 0x5C, 0x24, 0x08, 0x89, 0x54, 0x24, 0x10, 0x55, 0x56, 0x57, 0x48, 0x8B, 0xEC, 0x48];
/// Copies wait for the player to be in the world, one at a time.
const COPY_GAP: Duration = Duration::from_millis(600);

static ARMED: AtomicBool = AtomicBool::new(false);
static BASE: AtomicUsize = AtomicUsize::new(0);
static LOGS: AtomicU32 = AtomicU32::new(0);
const LOG_MAX: u32 = 2000;

struct Ledger {
    name: String,
    flags: HashSet<u32>,
}
static LEDGER: Mutex<Option<Ledger>> = Mutex::new(None);
/// Copies to give: (kind, id, who).
static PENDING: Mutex<Vec<(u8, u32, String)>> = Mutex::new(Vec::new());
static LAST_COPY: Mutex<Option<Instant>> = Mutex::new(None);
static SEEDED_LOAD: AtomicU32 = AtomicU32::new(u32::MAX);
static SKIP_NOTICES: Mutex<Option<HashSet<u32>>> = Mutex::new(None);

fn peek<T: Copy + Default>(addr: usize) -> T {
    if addr < 0x10000 {
        return T::default();
    }
    // SAFETY: callers pass fields of live game objects (MapItemMan nodes found by the game's own lookup).
    unsafe { (addr as *const T).read_volatile() }
}

fn logging() -> bool {
    LOGS.fetch_add(1, Ordering::Relaxed) < LOG_MAX
}

fn lobby() -> Option<LobbyState> {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state)
}

fn in_session() -> bool {
    matches!(lobby(), Some(LobbyState::Host | LobbyState::Client))
}

fn ledger_file(name: &str) -> Option<std::path::PathBuf> {
    let clean: String = name.chars().map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' { c } else { '_' }).collect();
    let dir = crate::logger::active_log_dir()?.parent()?.join("ledger");
    let _ = std::fs::create_dir_all(&dir);
    Some(dir.join(format!("{}.txt", clean.trim())))
}

/// The current character's ledger (loaded on first use and when the character changes).
fn with_ledger<R>(f: impl FnOnce(&mut Ledger) -> R) -> Option<R> {
    let name = crate::flag_sync::own_name();
    if name == "Your partner" {
        return None;
    }
    let mut guard = LEDGER.lock().ok()?;
    if guard.as_ref().map(|l| l.name.as_str()) != Some(name.as_str()) {
        let flags = ledger_file(&name)
            .and_then(|p| std::fs::read_to_string(p).ok())
            .map(|t| t.lines().filter_map(|l| l.trim().parse().ok()).collect())
            .unwrap_or_default();
        *guard = Some(Ledger { name, flags });
    }
    guard.as_mut().map(f)
}

/// An item-lot flag this character took (flag_sync's setter hook, copies, the own-world seed).
pub fn note_taken(flag: u32) {
    let added = with_ledger(|l| l.flags.insert(flag).then(|| l.name.clone())).flatten();
    if let Some(name) = added
        && let Some(path) = ledger_file(&name)
    {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(f, "{flag}");
        }
    }
}

/// Whether this character already has the item behind `flag`: its ledger, or (in its own world) the flag itself.
fn already_taken(flag: u32) -> bool {
    with_ledger(|l| l.flags.contains(&flag)).unwrap_or(false)
        || (crate::flag_sync::this_world_type() == 0 && crate::flag_sync::read_flag(flag) == Some(true))
}

/// A guest's own award of a lot it already has (a copy came first): skipped, so it is not given twice.
pub fn award_is_double(lot: u32) -> bool {
    if lobby() != Some(LobbyState::Client) || crate::flag_sync::this_world_type() == 0 {
        return false;
    }
    let Some(flag) = crate::flag_sync::lot_flag(lot) else {
        return false;
    };
    let double = with_ledger(|l| l.flags.contains(&flag)).unwrap_or(false);
    if double && logging() {
        log::info!("items_both: lot {lot} (flag {flag}) awarded again on this guest — it already has it; skipped");
    }
    double
}

/// flag_sync's award hook: an event script gave this game's player a lot.
pub fn event_lot_awarded(lot: u32) {
    if !ARMED.load(Ordering::Relaxed) || crate::flag_sync::remembrance_lot(lot) || crate::flag_sync::lot_flag(lot).is_none() {
        return;
    }
    if logging() {
        log::info!("items_both: an event script gave lot {lot} — the other players get theirs");
    }
    crate::progress::report(KIND_EVENT_LOT, lot, crate::flag_sync::own_name());
}

/// Another game's player found a treasure / got an event reward: this player gets their own copy (queued for a moment
/// it is in the world).
pub fn on_progress(kind: u8, id: u32, who: &str) {
    if kind == KIND_TREASURE && crate::solo_rules::live_own_pickups() {
        // Each player picks up its own (test 1): another player's pickup leaves this one's item on the ground.
        return;
    }
    if let Ok(mut q) = PENDING.lock()
        && q.len() < 256
    {
        q.push((kind, id, who.to_string()));
    }
}

fn give_copy(kind: u8, id: u32, who: &str) {
    let (lot, flag, what) = match kind {
        KIND_TREASURE => (crate::flag_sync::treasure_lot(id), Some(id), "found an item"),
        _ => (Some(id), crate::flag_sync::lot_flag(id), "received a reward"),
    };
    let (Some(lot), Some(flag)) = (lot, flag) else {
        log::warn!("items_both: {who}'s {} ({id}) is not a known lot here", if kind == KIND_TREASURE { "treasure" } else { "reward" });
        return;
    };
    if already_taken(flag) {
        log::info!("items_both: {who} {what} (lot {lot}, flag {flag}) — this character already has it");
        return;
    }
    crate::flag_sync::give_lot(lot);
    note_taken(flag);
    crate::flag_sync::keep_for_home(flag);
    log::info!("items_both: {who} {what} — gave this player lot {lot} (flag {flag})");
    if !crate::solo_rules::live_quiet_items() {
        crate::flag_sync::show_notice(format!("{who} {what} — you got yours"));
    }
}

/// The flags of the pickup's nodes (as `0x14055CD10` walks them).
fn pickup_flags(man: usize, handle: u32) -> Vec<u32> {
    let base = BASE.load(Ordering::Relaxed);
    let find = base + FIND_NODE_OFFSET;
    if man < 0x10000 || !crate::patch::code_matches(find, &FIND_NODE_PROLOGUE) {
        return Vec::new();
    }
    // SAFETY: the byte-checked lookup the pickup itself calls first (rcx MapItemMan, edx handle) -> node or null, on
    // the game thread inside the pickup's own call.
    let mut node = unsafe { std::mem::transmute::<usize, extern "win64" fn(usize, u32) -> usize>(find)(man, handle) };
    let mut flags = Vec::new();
    if node < 0x10000 {
        return flags;
    }
    for _ in 0..16 {
        let child = peek::<usize>(node + 0x10);
        if child < 0x10000 {
            break;
        }
        node = child;
    }
    for _ in 0..16 {
        if node < 0x10000 {
            break;
        }
        let flag = peek::<u32>(node + 0x28);
        if flag != 0 && flag != u32::MAX {
            flags.push(flag);
        }
        node = peek::<usize>(node + 0x18);
    }
    flags
}

fn call_original(r: &Registers, ori: usize) -> u64 {
    // SAFETY: `ori` is ilhook's trampoline for `0x14055CD10(rcx, edx)`; extra arguments are inert.
    let ori_fn: extern "win64" fn(u64, u64, u64, u64) -> u64 = unsafe { std::mem::transmute(ori) };
    ori_fn(r.rcx, r.rdx, r.r8, r.r9)
}

fn gate_pickup(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let unique = catch_unwind(AssertUnwindSafe(|| {
        if !crate::solo_rules::live_items_both() {
            return Vec::new();
        }
        pickup_flags(r.rcx as usize, r.rdx as u32)
            .into_iter()
            .filter(|f| crate::flag_sync::treasure_lot(*f).is_some())
            .collect::<Vec<_>>()
    }))
    .unwrap_or_default();
    let session = in_session();
    if !unique.is_empty() && unique.iter().all(|f| already_taken(*f)) {
        // This character has it already (taken in its own world, or a copy): the partner gets theirs.
        let first = SKIP_NOTICES.lock().ok().is_some_and(|mut s| s.get_or_insert_with(HashSet::new).insert(unique[0]));
        if first {
            log::info!("items_both: a treasure this character already has (flags {unique:?}) — not taken twice");
            crate::flag_sync::show_notice("You already have this item".to_string());
            if session && !crate::solo_rules::live_own_pickups() {
                for f in &unique {
                    crate::progress::report(KIND_TREASURE, *f, crate::flag_sync::own_name());
                }
            }
        }
        return 0;
    }
    let ret = call_original(r, ori);
    let _ = catch_unwind(AssertUnwindSafe(|| {
        for f in &unique {
            note_taken(*f);
            crate::flag_sync::keep_for_home(*f);
            if session && !crate::solo_rules::live_own_pickups() {
                crate::progress::report(KIND_TREASURE, *f, crate::flag_sync::own_name());
            }
        }
        if !unique.is_empty() && logging() {
            let note = match (session, crate::solo_rules::live_own_pickups()) {
                (false, _) => "",
                (true, true) => " — the other players pick up their own",
                (true, false) => " — the other players get theirs",
            };
            log::info!("items_both: picked up a treasure (flags {unique:?}, world type {}){note}", crate::flag_sync::this_world_type());
        }
    }));
    ret as usize
}

/// Per frame on the game thread: give queued copies; seed the ledger at each own-world load.
pub fn tick() {
    if !ARMED.load(Ordering::Relaxed) {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let present = crate::sdk::with_active_main_player(|_| ()).is_some();
        if !present {
            return;
        }
        seed();
        let due = LAST_COPY.lock().ok().is_some_and(|t| t.is_none_or(|t| t.elapsed() >= COPY_GAP));
        if !due {
            return;
        }
        let next = PENDING.lock().ok().and_then(|mut q| if q.is_empty() { None } else { Some(q.remove(0)) });
        if let Some((kind, id, who)) = next {
            if let Ok(mut t) = LAST_COPY.lock() {
                *t = Some(Instant::now());
            }
            give_copy(kind, id, &who);
        }
    }));
}

/// At each load of this character's own world: every treasure flag already on there goes into its ledger (also what
/// it took before the mod).
fn seed() {
    if crate::flag_sync::this_world_type() != 0 {
        return;
    }
    let load = crate::world_load::seq();
    if SEEDED_LOAD.swap(load, Ordering::Relaxed) == load {
        return;
    }
    let flags = crate::flag_sync::treasure_flags();
    if flags.is_empty() {
        SEEDED_LOAD.store(u32::MAX, Ordering::Relaxed);
        return;
    }
    let mut added = 0;
    for f in flags {
        if crate::flag_sync::read_flag(f) == Some(true) && with_ledger(|l| !l.flags.contains(&f)).unwrap_or(false) {
            note_taken(f);
            added += 1;
        }
    }
    let total = with_ledger(|l| l.flags.len()).unwrap_or(0);
    log::info!("items_both: own world loaded — {added} treasure flag(s) added to this character's ledger ({total} in all)");
    // 2026-12-02: a pickup this character took (in its ledger) lay on its ground again. Which ledger flags this world
    // has off right at the load (the save never had them, or they went off before) - log only.
    let mut off: Vec<u32> = with_ledger(|l| {
        l.flags
            .iter()
            .copied()
            .filter(|f| crate::flag_sync::treasure_lot(*f).is_some() && crate::flag_sync::read_flag(*f) == Some(false))
            .collect()
    })
    .unwrap_or_default();
    if !off.is_empty() {
        off.sort_unstable();
        log::info!(
            "items_both: own world loaded — {} treasure flag(s) this character took are off in this world (their pickups show again): {off:?}",
            off.len()
        );
    }
}

pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    let site = base + PICKUP_OFFSET;
    if !crate::patch::code_matches(site, &PICKUP_PROLOGUE) {
        log::warn!("items_both: the map pickup at {site:#x} moved; treasure copies off");
        return;
    }
    // SAFETY: a byte-verified entry (mov/push/lea only in the stolen bytes); the body calls the original or returns 0.
    match unsafe { hook_closure_retn(site, gate_pickup, CallbackOption::None, HookFlags::empty()) } {
        Ok(h) => {
            std::mem::forget(h);
            ARMED.store(true, Ordering::Relaxed);
            log::info!("items_both: the map pickup hooked at {site:#x}");
        }
        Err(e) => log::error!("items_both: hooking the map pickup failed: {e:?}"),
    }
}
