//! Fork (2026-12-02): where quest flags live in each flag world mode. It began as a log; its mode-switch hook now also
//! drives solo_feel's personal groups, grace_map's rebuild counter and flag_sync's settle window, and its group lookup
//! ([`node`]) is flag_sync's pickup plan. Owner's rule 3: "If the guest and the
//! host are at the same step while the guest is in the host world, they should be able to continue the quests
//! together." Static analysis of 2.7.2.0 (docs/PORT-2.7.2.0.md item 64): every quest NPC keeps its steps in a 20-flag
//! block in 3100-4999 (disposition X0..X4, phase X5..); the flag store maps a group (id / [flagman+0x1C] = 1000) to a
//! node of the map at flagman+0x38 (MSVC tree: head, root `[head+8]`, left +0 / right +0x10, nil byte +0x19, key
//! +0x20, type +0x28: 1 = an index into the save's own block array, 2 = a per-world buffer pointer +0x30). Whether a
//! guest's groups 0-9 point at the host's per-world copy (case B) or stay its own save's (case A) decides how a
//! "same step" is read; the mode switch `0x1405D20C0(flagman, mode)` is logged with every interesting group's node.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use ilhook::x64::{CallbackOption, HookFlags, Registers};

const MODE_SWITCH_OFFSET: usize = 0x1_405d_20c0 - 0x1_4000_0000;
const MODE_SWITCH_PROLOGUE: [u8; 15] = [0x48, 0x89, 0x5C, 0x24, 0x08, 0x57, 0x48, 0x83, 0xEC, 0x20, 0x8B, 0xFA, 0x48, 0x8B, 0xD9];
/// Groups logged one by one: story / NPC blocks (0-9), grace groups, gift lots (400), a key-item group (710).
const GROUPS: [u32; 18] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 60, 62, 71, 73, 76, 400, 710, 1000];

static BASE: AtomicUsize = AtomicUsize::new(0);
static LOGS: AtomicU32 = AtomicU32::new(0);
static SWITCHES: AtomicU32 = AtomicU32::new(0);

/// How many flag world mode switches ran (grace_map rebuilds its overlay after each).
pub fn mode_switches() -> u32 {
    SWITCHES.load(Ordering::Relaxed)
}

fn peek<T: Copy + Default>(addr: usize) -> T {
    if addr < 0x10000 {
        return T::default();
    }
    // SAFETY: callers pass fields of the live flag manager and its own map nodes.
    unsafe { (addr as *const T).read_volatile() }
}

/// The group's node (the getter's own search), or None.
pub(crate) fn node(fm: usize, group: u32) -> Option<usize> {
    let head = peek::<usize>(fm + 0x38);
    if head < 0x10000 {
        return None;
    }
    let mut best = head;
    let mut cur = peek::<usize>(head + 8);
    for _ in 0..64 {
        if cur < 0x10000 || peek::<u8>(cur + 0x19) != 0 {
            break;
        }
        if peek::<u32>(cur + 0x20) < group {
            cur = peek::<usize>(cur + 0x10);
        } else {
            best = cur;
            cur = peek::<usize>(cur);
        }
    }
    (best != head && peek::<u32>(best + 0x20) == group).then_some(best)
}

fn describe(fm: usize, group: u32) -> String {
    match node(fm, group) {
        None => format!("{group}: none"),
        Some(n) => match peek::<u32>(n + 0x28) {
            1 => format!("{group}: own save #{}", peek::<u32>(n + 0x30)),
            2 => format!("{group}: world buffer {:#x}", peek::<usize>(n + 0x30)),
            t => format!("{group}: type {t}"),
        },
    }
}

/// (own save, world buffer, other) node counts over a group range.
fn census(fm: usize, groups: std::ops::RangeInclusive<u32>) -> (u32, u32, u32) {
    let mut c = (0, 0, 0);
    for g in groups {
        match node(fm, g).map(|n| peek::<u32>(n + 0x28)) {
            Some(1) => c.0 += 1,
            Some(2) => c.1 += 1,
            Some(_) => c.2 += 1,
            None => {}
        }
    }
    c
}

fn log_mode_switch(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    // SAFETY: `ori` is ilhook's trampoline for `void(flagman, mode)`; extra arguments are inert.
    let ori_fn: extern "win64" fn(u64, u64, u64, u64) -> u64 = unsafe { std::mem::transmute(ori) };
    let fm = r.rcx as usize;
    let before = peek::<u32>(fm + 0x78);
    let _ = catch_unwind(AssertUnwindSafe(|| crate::solo_feel::personal_before(fm)));
    let ret = ori_fn(r.rcx, r.rdx, r.r8, r.r9);
    let _ = catch_unwind(AssertUnwindSafe(|| crate::solo_feel::personal_after(fm, r.rdx as u32)));
    SWITCHES.fetch_add(1, Ordering::Relaxed);
    crate::flag_sync::world_reset_now();
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let mode = r.rdx as u32;
        if LOGS.fetch_add(1, Ordering::Relaxed) >= 200 {
            return;
        }
        let groups: Vec<String> = GROUPS.iter().map(|g| describe(fm, *g)).collect();
        log::info!(
            "quest_watch: flag world mode {before} -> {mode} (group size {}): {}; groups 0-9 {:?}, 60-99 {:?} (own, world, other)",
            peek::<u32>(fm + 0x1C),
            groups.join(", "),
            census(fm, 0..=9),
            census(fm, 60..=99)
        );
    }));
    ret as usize
}

pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    let site = base + MODE_SWITCH_OFFSET;
    if !crate::patch::code_matches(site, &MODE_SWITCH_PROLOGUE) {
        log::warn!("quest_watch: the flag mode switch at {site:#x} moved; not hooked");
        return;
    }
    // SAFETY: a byte-verified entry (mov/push/sub only in the stolen bytes); the body calls the original, then reads.
    match unsafe { crate::hook::place_retn("quest_watch: MODE_SWITCH_OFFSET", site, log_mode_switch, CallbackOption::None, HookFlags::empty()) } {
        Ok(h) => {
            std::mem::forget(h);
            log::info!("quest_watch: the flag mode switch hooked at {site:#x}");
        }
        Err(e) => log::error!("quest_watch: hooking the flag mode switch failed: {e:?}"),
    }
}
