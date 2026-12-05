//! Fork (2026-12-02): why a door's "Open" prompt is missing. Owner, second two-PC run: the door at the end of
//! the Stranded Graveyard (after the lift, into Limgrave) showed no prompt on either game. Read only: nothing
//! here changes the game.
//!
//! Static analysis of 2.7.2.0 (docs/PORT-2.7.2.0.md item 71): the EMEVD action-button condition
//! (`CS::EcTestActionButtonRegion`, vtable `0x142A5FEA8`) is tested by `0x140577F90(cond, _, CSEmkEventIns*)`;
//! the condition holds the ActionButtonParam id at +0x28, the entity at +0x2C, the verdict in bit 0 of +0x18. The
//! test first gives up if an earlier condition of its group already decides it (an AND with a false one, an OR
//! with a true one), then finds the player and the entity, then asks the region system `0x140A67800(sys,
//! player, target, abp id, key)` (the only caller is this test), and only then the button manager (invalid /
//! greyout flags, riding, HUD state), which shows the prompt. Nothing in that path reads the session, the world
//! owner or the chr type. So this logs, per (event, slot, button, entity), whether the region was reached and its
//! answer, and the verdict; and once per event its EMEVD instructions (bank[id] and the first argument bytes):
//! the script's own earlier conditions are what a "not reached" points at.

use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicUsize, Ordering};

use ilhook::x64::{CallbackOption, HookFlags, Registers, hook_closure_retn};

const TEST_OFFSET: usize = 0x1_4057_7f90 - 0x1_4000_0000;
const TEST_PROLOGUE: [u8; 18] =
    [0x48, 0x8B, 0xC4, 0x55, 0x57, 0x41, 0x56, 0x48, 0x8D, 0x68, 0x88, 0x48, 0x81, 0xEC, 0x60, 0x01, 0x00, 0x00];
const REGION_OFFSET: usize = 0x1_40a6_7800 - 0x1_4000_0000;
const REGION_PROLOGUE: [u8; 16] = [0x48, 0x8B, 0xC4, 0x41, 0x54, 0x41, 0x56, 0x41, 0x57, 0x48, 0x81, 0xEC, 0x80, 0x00, 0x00, 0x00];
/// `CSEmkEventIns`'s vtable (the asking event).
const EVENT_VTABLE_OFFSET: usize = 0x1_42a6_2d40 - 0x1_4000_0000;

static BASE: AtomicUsize = AtomicUsize::new(0);
/// Inside a test: the region system was asked (1 = false, 2 = true; 0 = not asked).
static IN_TEST: AtomicBool = AtomicBool::new(false);
static REGION: AtomicU8 = AtomicU8::new(0);
const LOG_MAX: u32 = 3000;
static LOGS: AtomicU32 = AtomicU32::new(0);
const DUMP_MAX: usize = 600;
type Key = (u32, u16, i32, i32);
/// (region, verdict, changes logged) per key.
type Seen = HashMap<Key, (u8, u8, u16)>;
static SEEN: Mutex<Option<Seen>> = Mutex::new(None);
/// Changes logged per (event, slot, button, entity): the 2026-12-02 rig run used the whole budget in 20 minutes on
/// one key flipping between "not reached" and "region" every frame (the host's log ended 21:40:54, before the join).
const KEY_LOG_MAX: u16 = 8;
static KEY_QUIET: AtomicU32 = AtomicU32::new(0);
/// Whether the last note was in a session: the per-door counts start over when it changes (test 2: the Chapel doors used
/// their 8 lines alone, before the join, so the guest's try in the session was not logged).
static WAS_IN_SESSION: AtomicBool = AtomicBool::new(false);
static DUMPED: Mutex<Option<HashSet<u32>>> = Mutex::new(None);

fn peek<T: Copy + Default>(addr: usize) -> T {
    if addr < 0x10000 {
        return T::default();
    }
    // SAFETY: callers pass fields of live game objects (or ranges checked by `readable`).
    unsafe { (addr as *const T).read_volatile() }
}

/// Whether `len` bytes at `addr` are committed, readable memory.
pub(crate) fn readable(addr: usize, len: usize) -> bool {
    use windows::Win32::System::Memory::{MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_GUARD, PAGE_NOACCESS, VirtualQuery};
    if addr < 0x10000 {
        return false;
    }
    let mut info = MEMORY_BASIC_INFORMATION::default();
    // SAFETY: VirtualQuery only fills our local struct.
    let n = unsafe { VirtualQuery(Some(addr as *const _), &mut info, std::mem::size_of::<MEMORY_BASIC_INFORMATION>()) };
    if n == 0 || info.State != MEM_COMMIT || info.Protect.0 & (PAGE_NOACCESS.0 | PAGE_GUARD.0) != 0 {
        return false;
    }
    let end = info.BaseAddress as usize + info.RegionSize;
    addr + len <= end
}

fn code_reads(site: usize, expected: &[u8]) -> bool {
    (0..expected.len()).all(|i| peek::<u8>(site + i) == expected[i])
}

fn install_one(name: &str, site: usize, prologue: &[u8], body: fn(*mut Registers, usize) -> usize) {
    if !code_reads(site, prologue) {
        log::warn!("door_watch: {name} at {site:#x} does not read as expected; not hooked");
        return;
    }
    // SAFETY: a byte-checked function entry whose stolen bytes hold no relative instruction; the body calls the
    // original with the same registers and only reads afterwards.
    match unsafe { hook_closure_retn(site, body, CallbackOption::None, HookFlags::empty()) } {
        Ok(h) => {
            std::mem::forget(h);
            log::info!("door_watch: {name} hooked at {site:#x}");
        }
        Err(e) => log::warn!("door_watch: hooking {name} failed: {e:?}"),
    }
}

pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    install_one("the action-button region", base + REGION_OFFSET, &REGION_PROLOGUE, region_hook);
    install_one("the action-button condition", base + TEST_OFFSET, &TEST_PROLOGUE, test_hook);
}

fn call_original(r: &Registers, ori: usize) -> u64 {
    // SAFETY: ilhook's trampoline for a function of register arguments only (the condition test's three).
    let f: extern "win64" fn(u64, u64, u64, u64) -> u64 = unsafe { std::mem::transmute(ori) };
    f(r.rcx, r.rdx, r.r8, r.r9)
}

fn region_hook(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    // Five arguments: the fifth (the key) is at [rsp+0x28] at the entry.
    let key = peek::<u64>(r.rsp as usize + 0x28);
    // SAFETY: the trampoline of `0x140A67800(sys, player, target, abp id, key)`.
    let f: extern "win64" fn(u64, u64, u64, u64, u64) -> u64 = unsafe { std::mem::transmute(ori) };
    let ret = f(r.rcx, r.rdx, r.r8, r.r9, key);
    if IN_TEST.load(Ordering::Relaxed) {
        REGION.store(if ret as u8 != 0 { 2 } else { 1 }, Ordering::Relaxed);
    }
    ret as usize
}

fn test_hook(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    IN_TEST.store(true, Ordering::Relaxed);
    REGION.store(0, Ordering::Relaxed);
    let ret = call_original(r, ori);
    IN_TEST.store(false, Ordering::Relaxed);
    let region = REGION.load(Ordering::Relaxed);
    let _ = catch_unwind(AssertUnwindSafe(|| note(r.rcx as usize, r.r8 as usize, region)));
    ret as usize
}

pub(crate) fn event_of(event: usize) -> Option<(u32, u16)> {
    let base = BASE.load(Ordering::Relaxed);
    if base == 0 || event < 0x10000 || peek::<usize>(event) != base + EVENT_VTABLE_OFFSET {
        return None;
    }
    Some((peek::<u32>(event + 0x30), peek::<u16>(event + 0x34)))
}

fn note(cond: usize, event: usize, region: u8) {
    if cond < 0x10000 || LOGS.load(Ordering::Relaxed) >= LOG_MAX {
        return;
    }
    let (id, slot) = event_of(event).unwrap_or((0, 0));
    let abp = peek::<i32>(cond + 0x28);
    let entity = peek::<i32>(cond + 0x2c);
    let verdict = peek::<u8>(cond + 0x18) & 1;
    let key = (id, slot, abp, entity);
    {
        let Ok(mut seen) = SEEN.try_lock() else { return };
        let in_session = crate::boss_rules::in_session_now();
        if WAS_IN_SESSION.swap(in_session, Ordering::Relaxed) != in_session {
            for entry in seen.get_or_insert_with(HashMap::new).values_mut() {
                entry.2 = 0;
            }
        }
        let map = seen.get_or_insert_with(HashMap::new);
        let entry = map.entry(key).or_insert((u8::MAX, u8::MAX, 0));
        if (entry.0, entry.1) == (region, verdict) {
            return;
        }
        entry.0 = region;
        entry.1 = verdict;
        entry.2 = entry.2.saturating_add(1);
        if entry.2 > KEY_LOG_MAX {
            let q = KEY_QUIET.fetch_add(1, Ordering::Relaxed) + 1;
            if q.is_power_of_two() {
                log::info!("door_watch: event {id} slot {slot} button {abp} entity {entity} keeps changing ({q} changes not logged)");
            }
            return;
        }
    }
    let n = LOGS.fetch_add(1, Ordering::Relaxed) + 1;
    let reached = match region {
        0 => "not reached (an earlier condition of its group decided, or the entity is missing)",
        1 => "region: player not in it",
        _ => "region: player in it",
    };
    log::info!(
        "door_watch: #{n} event {id} slot {slot} button {abp} entity {entity}: {reached}; verdict {verdict} \
         (session {:?})",
        crate::sdk::with_instance::<eldenring::cs::CSSessionManager, _>(|s| crate::session::read(s).lobby_state)
    );
    if id != 0 {
        dump_event(id, event);
    }
}

/// Once per event id: its EMEVD instructions (`bank[id]` and up to 16 argument bytes each). Layout (static
/// analysis): `[event+0xA0]+8` = the EMEVD data; `[event+0xA8]` = the event's header (+8 instruction count,
/// +0x10 instruction offset); instruction i at data + `[data+0x28]` + offset + i*0x20 (u32 bank, u32 id, u64
/// argument length, i64 argument offset); raw arguments at data + `[data+0x78]` + offset. A common function's
/// parameters (X0_4 ...) are substituted elsewhere, so its raw arguments show the parameter slots' zeros.
/// Instructions read per event by [`instruction_ids`] (the longest common scripts are a few hundred).
const IDS_MAX: usize = 2048;

/// The (bank, index) of every instruction of a running event (`CSEmkEventIns`), in order: the same reads as
/// [`dump_event`] without the arguments. None when any part is unreadable (the caller then decides nothing).
pub(crate) fn instruction_ids(event: usize) -> Option<Vec<(u32, u32)>> {
    if !readable(event + 0xa0, 0x10) {
        return None;
    }
    let ctx = peek::<usize>(event + 0xa0);
    let header = peek::<usize>(event + 0xa8);
    if !readable(ctx + 8, 8) || !readable(header, 0x18) {
        return None;
    }
    let data = peek::<usize>(ctx + 8);
    if !readable(data, 0x80) {
        return None;
    }
    let count = peek::<u64>(header + 8) as usize;
    if count == 0 || count > IDS_MAX {
        return None;
    }
    let first = data + peek::<u64>(data + 0x28) as usize + peek::<u64>(header + 0x10) as usize;
    if !readable(first, count * 0x20) {
        return None;
    }
    Some((0..count).map(|i| (peek::<u32>(first + i * 0x20), peek::<u32>(first + i * 0x20 + 4))).collect())
}

/// The index of the instruction a running event is executing: `[event+0xD0]` points at it (the 1003 bank handler
/// `0x14056F3A7` / `0x14057021E`: r15 = r8 = the event, `[r8+0xD0]` the instruction, `[r8+0xD8]` its arguments).
/// Reliable inside an instruction's own handler (the 1003 "now" tests); None when unreadable or out of range.
pub(crate) fn current_index(event: usize) -> Option<usize> {
    if !readable(event + 0xa0, 0x38) {
        return None;
    }
    let ctx = peek::<usize>(event + 0xa0);
    let header = peek::<usize>(event + 0xa8);
    if !readable(ctx + 8, 8) || !readable(header, 0x18) {
        return None;
    }
    let data = peek::<usize>(ctx + 8);
    if !readable(data, 0x80) {
        return None;
    }
    let count = peek::<u64>(header + 8) as usize;
    let first = data + peek::<u64>(data + 0x28) as usize + peek::<u64>(header + 0x10) as usize;
    let now = peek::<usize>(event + 0xd0);
    if now < first || !(now - first).is_multiple_of(0x20) {
        return None;
    }
    let index = (now - first) / 0x20;
    (index < count).then_some(index)
}

pub(crate) fn dump_event(id: u32, event: usize) {
    {
        let Ok(mut done) = DUMPED.try_lock() else { return };
        let set = done.get_or_insert_with(HashSet::new);
        if set.len() >= DUMP_MAX || !set.insert(id) {
            return;
        }
    }
    if !readable(event + 0xa0, 0x10) {
        return;
    }
    let ctx = peek::<usize>(event + 0xa0);
    let header = peek::<usize>(event + 0xa8);
    if !readable(ctx + 8, 8) || !readable(header, 0x18) {
        return;
    }
    let data = peek::<usize>(ctx + 8);
    if !readable(data, 0x80) {
        return;
    }
    let count = peek::<u64>(header + 8).min(80) as usize;
    let first = data + peek::<u64>(data + 0x28) as usize + peek::<u64>(header + 0x10) as usize;
    let args = data + peek::<u64>(data + 0x78) as usize;
    if !readable(first, count * 0x20) {
        return;
    }
    let mut lines = Vec::new();
    for i in 0..count {
        let ins = first + i * 0x20;
        let (bank, op) = (peek::<u32>(ins), peek::<u32>(ins + 4));
        let (len, off) = (peek::<u64>(ins + 8) as usize, peek::<i64>(ins + 0x10));
        let at = args.wrapping_add(off as usize);
        let shown = len.min(16);
        let bytes = if off >= 0 && shown > 0 && readable(at, shown) {
            (0..shown).map(|k| format!("{:02x}", peek::<u8>(at + k))).collect::<Vec<_>>().join("")
        } else {
            String::new()
        };
        lines.push(format!("{bank}[{op}]({bytes})"));
    }
    for (k, chunk) in lines.chunks(16).enumerate() {
        log::info!("door_watch: event {id} instructions {}-: {}", k * 16, chunk.join(" "));
    }
}
