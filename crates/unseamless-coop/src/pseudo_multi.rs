//! Fork (2026-12-02): pseudo-multiplayer ("ceremony": Tanith's letters, Millicent's signs, NPC-world fights) in a
//! session. Owner's rule 6: the signs appear, the guest sees only the host's, and using one takes both players into
//! the fight. Static analysis of 2.7.2.0 (docs/PORT-2.7.2.0.md item 59):
//!
//! - the start `0x1409FC780(PMI = [GameMan+0xD90], req, out)` refuses a sign (req[0] == 0) when the lobby is a session
//!   host (3) or guest (6); the team path (req[0] != 0, join types -29 host / -30 guest, packet 0x74 read by the guest
//!   in `0x1409FEBA0`) keeps the session (SummonReloadStart: protocol 7);
//! - the end `0x140599950` (FinishDmyMulti) goes home through the go-home wrapper the fork skips for a living
//!   session player, which would strand both players in the NPC's world: [`ceremony_on`] lets that go-home run.
//!
//! This build only logs the ceremony steps (one walk-up to a sign in a session shows the whole flow) and keeps the
//! return trip working; steering a host's sign onto the team path comes after that log.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use eldenring::cs::CSSessionManager;
use ilhook::x64::{CallbackOption, HookFlags, Registers};

const GAME_MAN_OFFSET: usize = 0x1_43d7_09a8 - 0x1_4000_0000;
const CEREMONY_START_OFFSET: usize = 0x1_409f_c780 - 0x1_4000_0000;
pub(crate) const CEREMONY_START_PROLOGUE: [u8; 16] =
    [0x40, 0x55, 0x56, 0x57, 0x41, 0x54, 0x41, 0x55, 0x41, 0x56, 0x41, 0x57, 0x48, 0x83, 0xEC, 0x50];
const FINISH_OFFSET: usize = 0x1_4059_9950 - 0x1_4000_0000;
const FINISH_PROLOGUE: [u8; 15] = [0x48, 0x89, 0x5C, 0x24, 0x10, 0x48, 0x89, 0x74, 0x24, 0x18, 0x57, 0x48, 0x83, 0xEC, 0x20];
const TEAM_READ_OFFSET: usize = 0x1_409f_eba0 - 0x1_4000_0000;
const TEAM_READ_PROLOGUE: [u8; 20] =
    [0x48, 0x89, 0x5C, 0x24, 0x20, 0x55, 0x41, 0x56, 0x41, 0x57, 0x48, 0x8B, 0xEC, 0x48, 0x81, 0xEC, 0x80, 0x00, 0x00, 0x00];
const NPC_HOST_OFFSET: usize = 0x1_409f_9990 - 0x1_4000_0000;
const NPC_HOST_PROLOGUE: [u8; 18] =
    [0x40, 0x56, 0x57, 0x41, 0x56, 0x48, 0x83, 0xEC, 0x40, 0x48, 0xC7, 0x44, 0x24, 0x30, 0xFE, 0xFF, 0xFF, 0xFF];
const CLEANUP_OFFSET: usize = 0x1_409f_c150 - 0x1_4000_0000;
pub(crate) const CLEANUP_PROLOGUE: [u8; 18] =
    [0x48, 0x89, 0x5C, 0x24, 0x10, 0x48, 0x89, 0x6C, 0x24, 0x18, 0x56, 0x57, 0x41, 0x56, 0x48, 0x83, 0xEC, 0x20];

static BASE: AtomicUsize = AtomicUsize::new(0);
static LOGS: AtomicU32 = AtomicU32::new(0);
const LOG_MAX: u32 = 400;
static EXEMPTIONS: AtomicU32 = AtomicU32::new(0);

fn peek<T: Copy + Default>(addr: usize) -> T {
    if addr < 0x10000 {
        return T::default();
    }
    // SAFETY: callers pass fields of live game singletons or the hooked function's own arguments.
    unsafe { (addr as *const T).read_volatile() }
}

fn pmi() -> usize {
    let base = BASE.load(Ordering::Relaxed);
    if base == 0 {
        return 0;
    }
    let game_man = peek::<usize>(base + GAME_MAN_OFFSET);
    if game_man == 0 { 0 } else { peek::<usize>(game_man + 0xD90) }
}

/// (lobby state, protocol) of the session manager.
fn lobby_protocol() -> (u32, u32) {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| {
        let sm = s as *const CSSessionManager as usize;
        (peek::<u32>(sm + 0xC), peek::<u32>(sm + 0x10))
    })
    .unwrap_or((0, 0))
}

/// The ceremony's state words: (+0x174 state, +0x178 NPC host entity, +0x1A2 returning).
fn state() -> (u32, u32, u8) {
    let p = pmi();
    if p == 0 {
        return (0, 0, 0);
    }
    (peek::<u32>(p + 0x174), peek::<u32>(p + 0x178), peek::<u8>(p + 0x1A2))
}

/// Whether a pseudo-multiplayer fight is on (started, in the NPC's world, or returning from it): its go-home is the
/// fight's own return trip and must run.
pub fn ceremony_on() -> bool {
    let (st, host, returning) = state();
    st != 0 || host != 0 || returning != 0
}

/// The go-home skip lets a fight's return trip run (logged).
pub fn go_home_runs() -> bool {
    let on = ceremony_on();
    if on {
        let n = EXEMPTIONS.fetch_add(1, Ordering::Relaxed) + 1;
        if n <= 20 {
            log::info!("pseudo_multi: a go-home during a pseudo-multiplayer fight runs (state {:?}) #{n}", state());
        }
    }
    on
}

fn logging() -> bool {
    LOGS.fetch_add(1, Ordering::Relaxed) < LOG_MAX
}

fn call_original(r: &Registers, ori: usize) -> u64 {
    // SAFETY: `ori` is ilhook's trampoline for a register-argument function; extra arguments are inert.
    let ori_fn: extern "win64" fn(u64, u64, u64, u64) -> u64 = unsafe { std::mem::transmute(ori) };
    ori_fn(r.rcx, r.rdx, r.r8, r.r9)
}

fn caller(r: &Registers) -> usize {
    let ret = if r.rsp != 0 { peek::<usize>(r.rsp as usize) } else { 0 };
    ret.wrapping_sub(BASE.load(Ordering::Relaxed))
}

fn log_start(regs: *mut Registers, ori: usize) -> usize {
    // This site is also session_probe's map-move arm: one hook, both traces (before the original, entry registers).
    crate::session_probe::on_move_arm(regs);
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let before = catch_unwind(AssertUnwindSafe(|| {
        let req = r.rdx as usize;
        let p = r.rcx as usize;
        format!(
            "req kind {} host entity {} flag {} ceremony {} entry {} map {}; PMI +0xC {} +0x1C {} state {:?}; lobby/protocol {:?}; caller {:#x}",
            peek::<u32>(req),
            peek::<u32>(req + 4),
            peek::<u32>(req + 8),
            peek::<i32>(req + 0x10),
            peek::<i32>(req + 0x14),
            peek::<i32>(req + 0x28),
            peek::<i32>(p + 0xC),
            peek::<i32>(p + 0x1C),
            state(),
            lobby_protocol(),
            caller(r)
        )
    }))
    .unwrap_or_default();
    let ret = call_original(r, ori);
    if logging() {
        log::info!("pseudo_multi: start {before} -> {} (state now {:?})", ret as u8, state());
    }
    ret as usize
}

fn log_finish(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let before = catch_unwind(AssertUnwindSafe(|| {
        let game_man = peek::<usize>(BASE.load(Ordering::Relaxed) + GAME_MAN_OFFSET);
        format!(
            "success byte {} join type {} state {:?} lobby/protocol {:?} caller {:#x}",
            peek::<u8>(r.r8 as usize),
            peek::<i32>(game_man + 0xD84),
            state(),
            lobby_protocol(),
            caller(r)
        )
    }))
    .unwrap_or_default();
    if logging() {
        log::info!("pseudo_multi: the fight ends ({before})");
    }
    call_original(r, ori) as usize
}

fn log_team_read(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let before = state();
    let ret = call_original(r, ori);
    let after = state();
    if before != after && logging() {
        log::info!("pseudo_multi: the team-join read changed the state {before:?} -> {after:?} (lobby/protocol {:?})", lobby_protocol());
    }
    ret as usize
}

fn log_npc_host(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let before = state();
    let ret = call_original(r, ori);
    if logging() {
        log::info!("pseudo_multi: NPC host registered: state {before:?} -> {:?} (lobby/protocol {:?})", state(), lobby_protocol());
    }
    ret as usize
}

fn log_cleanup(regs: *mut Registers, ori: usize) -> usize {
    // This site is also session_probe's map-move run: one hook, both traces (before the original, entry registers).
    crate::session_probe::on_move_run(regs);
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    // The trip-home watch's probe lines read this object (docs/plans/2026-12-09b/06 decision 2; an atomic store).
    crate::join_speed::note_move_run(r.rcx as usize);
    let before = state();
    let protocol_before = lobby_protocol();
    let ret = call_original(r, ori);
    let after = state();
    if (before != (0, 0, 0) || after != (0, 0, 0)) && logging() {
        log::info!(
            "pseudo_multi: the load's ceremony cleanup: state {before:?} -> {after:?}, lobby/protocol {protocol_before:?} -> {:?}",
            lobby_protocol()
        );
    }
    ret as usize
}

fn install_retn(name: &str, site: usize, prologue: &[u8], body: fn(*mut Registers, usize) -> usize) {
    if !crate::patch::code_matches(site, prologue) {
        let seen = crate::patch::code_view(site, prologue.len());
        log::warn!("pseudo_multi: {name} at {site:#x} reads {seen:02x?}, expected {prologue:02x?}; not hooked");
        return;
    }
    // SAFETY: a byte-verified function entry (no relative instruction in the stolen bytes); the body forwards to the
    // original with the same registers.
    match unsafe { crate::hook::place_retn(name, site, body, CallbackOption::None, HookFlags::empty()) } {
        Ok(h) => {
            std::mem::forget(h);
            log::info!("pseudo_multi: {name} hooked at {site:#x}");
        }
        Err(e) => log::error!("pseudo_multi: hooking {name} failed: {e:?}"),
    }
}

pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    install_retn("ceremony start (log)", base + CEREMONY_START_OFFSET, &CEREMONY_START_PROLOGUE, log_start);
    install_retn("ceremony finish (log)", base + FINISH_OFFSET, &FINISH_PROLOGUE, log_finish);
    install_retn("team-join read (log)", base + TEAM_READ_OFFSET, &TEAM_READ_PROLOGUE, log_team_read);
    install_retn("NPC host registered (log)", base + NPC_HOST_OFFSET, &NPC_HOST_PROLOGUE, log_npc_host);
    install_retn("ceremony cleanup (log)", base + CLEANUP_OFFSET, &CLEANUP_PROLOGUE, log_cleanup);
}
