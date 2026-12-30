//! No burst of game messages makes this game close its own partner (docs/plans/2026-12-28/01, PORT item 186; the rules
//! are `unseamless_core::send_budget`).
//!
//! Static analysis of 2.7.2.0 (read-only). The network library's send `0x142641700(connection, type, data, len, flags)`
//! adds the message's chunks to the connection's count in flight (`+0xF0`) and refuses when that passes the socket's
//! limit (`[[connection+0x18]+0x58]`, compared at `0x14264178B`, read nowhere else); only the network thread gives chunks
//! back, once per tick. For a RELIABLE message `0x1423F7C60` answers a refusal by closing that player's connection
//! (reason 0x8101000100000000, its one place in the image). The numbers come from the session settings: the builder
//! `0x140CAF360` writes chunk 128, pool 4096, limit 256; then `0x140CB4F00` (the one function both the create
//! `0x140CB4DA0` and the join `0x140CB52A0` call) writes slots = player limit - 1, POOL = slots * 256 and the receive
//! pool 2048 over them. The library copies them into the socket (`0x1423FFA00`, `0x1426402C0`: settings +0x28 / +0x2C /
//! +0x30 / +0x38 -> socket +0x50 / +0x54 / +0x58 / +0x60) and allocates the pools from them.
//!
//! So the settings are changed where the game has just written them, before the session allocates anything
//! ([`SETTINGS_TAIL_OFFSET`]): limit, pool and receive pool then agree everywhere, nothing of a running session is
//! written, and nothing has to be put back. Both live switches are read there, once per session.
//!
//! The memory: every pool comes from the game's NETWORK heap, a fixed block of 15 MiB (`0x140E1CE8E` makes it, the
//! allocator object's pointer is at [`NETWORK_HEAP_OFFSET`]; `0x140CAD140` hands that object to the library). Its
//! interface answers the free bytes (slot 5) and the largest free block (slot 6), under its own lock. The second
//! allocation of a pool is not tested by the game (`0x142043710`), so the pools grow only when the largest block holds
//! everything (`send_budget::plan`).
//!
//! Re-find after an update: the reason constant 0x8101000100000000 leads to the close; the call before it to the send.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

use ilhook::x64::{CallbackOption, HookFlags, Registers};
use unseamless_core::send_budget as rules;

/// `0x140CB4F00` after its last write of the numbers: mov rax,[rdi+240h]; mov [rbx+60h],rax; mov rax,[rdi+248h] (rbx =
/// the settings, rdi = the session manager). The 18 bytes the hook moves; no relative operand, no jump target.
const SETTINGS_TAIL_OFFSET: usize = 0x1_40cb_5084 - 0x1_4000_0000;
const SETTINGS_TAIL_PROLOGUE: [u8; 18] =
    [0x48, 0x8B, 0x87, 0x40, 0x02, 0x00, 0x00, 0x48, 0x89, 0x43, 0x60, 0x48, 0x8B, 0x87, 0x48, 0x02, 0x00, 0x00];
/// Landmarks, not hooked: the builder's chunk size, pool and limit; the slots and the pool `0x140CB4F00` makes of them;
/// its receive pool.
const SETTINGS_BUILDER_OFFSET: usize = 0x1_40ca_f3c0 - 0x1_4000_0000;
const SETTINGS_BUILDER_PROLOGUE: [u8; 21] =
    [0xC7, 0x41, 0x28, 0x80, 0x00, 0x00, 0x00, 0xC7, 0x41, 0x2C, 0x00, 0x10, 0x00, 0x00, 0xC7, 0x41, 0x30, 0x00, 0x01, 0x00, 0x00];
const SETTINGS_POOL_OFFSET: usize = 0x1_40cb_4fb8 - 0x1_4000_0000;
const SETTINGS_POOL_PROLOGUE: [u8; 11] = [0xFF, 0xC8, 0x89, 0x43, 0x24, 0xC1, 0xE0, 0x08, 0x89, 0x43, 0x2C];
const SETTINGS_RECV_OFFSET: usize = 0x1_40cb_504f - 0x1_4000_0000;
const SETTINGS_RECV_PROLOGUE: [u8; 7] = [0xC7, 0x43, 0x38, 0x00, 0x08, 0x00, 0x00];

/// The NETWORK heap's allocator object (a pointer the game sets once at boot), its class's vtable, and the two size
/// questions of its interface: free bytes (slot 5) and largest free block (slot 6), both `(this) -> bytes`.
const NETWORK_HEAP_OFFSET: usize = 0x1_43d8_e3f8 - 0x1_4000_0000;
/// The network set-up's read of that pointer (mov rax,[rip+x]): what it hands to the library as its allocator.
const NETWORK_HEAP_READ_OFFSET: usize = 0x1_40ca_d17d - 0x1_4000_0000;
const NETWORK_HEAP_READ_PROLOGUE: [u8; 7] = [0x48, 0x8B, 0x05, 0x74, 0x12, 0x0E, 0x03];
const NETWORK_HEAP_VTABLE_OFFSET: usize = 0x1_42be_3cd0 - 0x1_4000_0000;
const HEAP_FREE_OFFSET: usize = 0x1_40e2_0fb0 - 0x1_4000_0000;
const HEAP_FREE_PROLOGUE: [u8; 19] =
    [0x48, 0x8B, 0x49, 0x08, 0x48, 0x85, 0xC9, 0x74, 0x07, 0x48, 0x8B, 0x01, 0x48, 0xFF, 0x60, 0x28, 0x33, 0xC0, 0xC3];
const HEAP_LARGEST_OFFSET: usize = 0x1_40e2_0fe0 - 0x1_4000_0000;
const HEAP_LARGEST_PROLOGUE: [u8; 19] =
    [0x48, 0x8B, 0x49, 0x08, 0x48, 0x85, 0xC9, 0x74, 0x07, 0x48, 0x8B, 0x01, 0x48, 0xFF, 0x60, 0x30, 0x33, 0xC0, 0xC3];

/// The library's send: three register saves, the 15 bytes the hook moves. Log only (the peak around a world reset).
const LIB_SEND_OFFSET: usize = 0x1_4264_1700 - 0x1_4000_0000;
const LIB_SEND_PROLOGUE: [u8; 15] = [0x48, 0x89, 0x5C, 0x24, 0x08, 0x48, 0x89, 0x6C, 0x24, 0x10, 0x48, 0x89, 0x74, 0x24, 0x18];
/// The close of a player whose reliable message was refused: mov rcx,[rbx+18h]; mov r9b,1; mov r8,8101000100000000h.
/// The 17 bytes the hook moves; reached only by falling through the two tests before it. Log only.
const REFUSED_OFFSET: usize = 0x1_423f_7cc0 - 0x1_4000_0000;
const REFUSED_PROLOGUE: [u8; 17] =
    [0x48, 0x8B, 0x4B, 0x18, 0x41, 0xB1, 0x01, 0x49, 0xB8, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x01, 0x81];

/// The settings' fields.
const SLOTS: usize = 0x24;
const CHUNK: usize = 0x28;
const POOL: usize = 0x2C;
const LIMIT: usize = 0x30;
const RECV_CHUNK: usize = 0x34;
const RECV: usize = 0x38;

const LINES_MAX: u32 = 60;
static SETUP_LINES: AtomicU32 = AtomicU32::new(0);
static PEAK_LINES: AtomicU32 = AtomicU32::new(0);
static REFUSED_LINES: AtomicU32 = AtomicU32::new(0);

static BASE: AtomicUsize = AtomicUsize::new(0);
/// The heap's two questions read as charted (checked at install).
static HEAP_READABLE: AtomicBool = AtomicBool::new(false);
/// The chunks a partner may have in flight in the last session set up (0: none yet), for the lines.
static BUDGET: AtomicU32 = AtomicU32::new(0);
/// A world reset's peak is being watched; the most chunks seen in flight to one partner, and that connection's limit.
static WATCHING: AtomicBool = AtomicBool::new(false);
static PEAK: AtomicU32 = AtomicU32::new(0);
static PEAK_LIMIT: AtomicU32 = AtomicU32::new(0);

fn peek<T: Copy + Default>(addr: usize) -> T {
    if addr < 0x10000 {
        return T::default();
    }
    // SAFETY: callers pass fields of live game objects.
    unsafe { (addr as *const T).read_volatile() }
}

pub(crate) fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    let reads = |offset: usize, bytes: &[u8]| crate::patch::code_matches(base + offset, bytes);
    HEAP_READABLE.store(
        reads(NETWORK_HEAP_READ_OFFSET, &NETWORK_HEAP_READ_PROLOGUE)
            && reads(HEAP_FREE_OFFSET, &HEAP_FREE_PROLOGUE)
            && reads(HEAP_LARGEST_OFFSET, &HEAP_LARGEST_PROLOGUE),
        Ordering::Relaxed,
    );
    if reads(SETTINGS_BUILDER_OFFSET, &SETTINGS_BUILDER_PROLOGUE)
        && reads(SETTINGS_POOL_OFFSET, &SETTINGS_POOL_PROLOGUE)
        && reads(SETTINGS_RECV_OFFSET, &SETTINGS_RECV_PROLOGUE)
    {
        place("send_budget: the session settings", base + SETTINGS_TAIL_OFFSET, &SETTINGS_TAIL_PROLOGUE, |r| on_settings(r.rbx as usize));
    } else {
        log::warn!("send_budget: the session settings do not read as expected; the game's own limits stay");
    }
    place("send_budget: the library's send", base + LIB_SEND_OFFSET, &LIB_SEND_PROLOGUE, on_send);
    place("send_budget: the close for a refused message", base + REFUSED_OFFSET, &REFUSED_PROLOGUE, on_refused);
}

/// One register-preserving hook on byte-checked code: the game's own code runs on after it.
fn place(name: &'static str, site: usize, bytes: &[u8], body: fn(&Registers)) {
    if !crate::patch::code_matches(site, bytes) {
        log::warn!("{name} at {site:#x} does not read as expected; not hooked");
        return;
    }
    // SAFETY: the byte-checked instructions hold no relative operand and no jump lands inside them; the body gets the
    // saved registers of this call read-only and lets no panic out.
    let hook = unsafe {
        crate::hook::place_jmp_back(
            name,
            site,
            move |regs: *mut Registers| {
                let _ = catch_unwind(AssertUnwindSafe(|| body(&*regs)));
            },
            CallbackOption::None,
            HookFlags::empty(),
        )
    };
    match hook {
        Ok(h) => {
            std::mem::forget(h);
            log::info!("{name} hooked at {site:#x}");
        }
        Err(e) => log::warn!("{name}: hook failed: {e:?}"),
    }
}

/// (free bytes, largest free block) of the game's network heap; None when its object is not the charted one.
fn network_heap() -> Option<(u64, u64)> {
    let base = BASE.load(Ordering::Relaxed);
    if base == 0 || !HEAP_READABLE.load(Ordering::Relaxed) {
        return None;
    }
    let heap = peek::<usize>(base + NETWORK_HEAP_OFFSET);
    if heap < 0x10000 || peek::<usize>(heap) != base + NETWORK_HEAP_VTABLE_OFFSET {
        return None;
    }
    type Ask = extern "win64" fn(usize) -> u64;
    // SAFETY: two byte-checked functions of the vtable-checked allocator object, its own size questions: they take the
    // object alone, hold the heap's lock for the read, and change nothing.
    unsafe {
        let ask = |offset: usize| std::mem::transmute::<usize, Ask>(base + offset)(heap);
        Some((ask(HEAP_FREE_OFFSET), ask(HEAP_LARGEST_OFFSET)))
    }
}

/// The game has just written the settings of a session it is about to create or join (the game thread).
fn on_settings(settings: usize) {
    if settings < 0x10000 {
        return;
    }
    let field = |at: usize| peek::<u32>(settings + at);
    let s = rules::Settings {
        slots: field(SLOTS),
        chunk: field(CHUNK),
        pool: field(POOL),
        limit: field(LIMIT),
        recv_chunk: field(RECV_CHUNK),
        recv: field(RECV),
    };
    let (send_on, recv_on) = (crate::solo_rules::live_send_budget(), crate::solo_rules::live_recv_pool_large());
    let heap = network_heap();
    let plan = rules::plan(s, heap.map(|(_, largest)| largest), send_on, recv_on);
    for (at, was, now) in [(POOL, s.pool, plan.pool), (LIMIT, s.limit, plan.limit), (RECV, s.recv, plan.recv)] {
        if was != now {
            // SAFETY: an aligned u32 of the settings the game is filling in on this thread's stack; nothing has read it yet.
            unsafe { ((settings + at) as *mut u32).write(now) };
        }
    }
    BUDGET.store(plan.limit, Ordering::Relaxed);
    if !crate::door_watch::take_line(&SETUP_LINES, LINES_MAX, "send_budget: session set-ups") {
        return;
    }
    let heap = heap.map_or("not readable".to_string(), |(free, largest)| {
        format!("{} KiB free, largest block {} KiB", free / 1024, largest / 1024)
    });
    let note = if send_on && !s.send_known() || recv_on && !s.recv_known() { "; not all the game's own numbers: those are left alone" } else { "" };
    log::info!(
        "send_budget: limit {} -> {} chunks a partner ({} partner(s) at most; shared pool {} -> {}; network heap {heap}{note})",
        s.limit,
        plan.limit,
        s.slots,
        s.pool,
        plan.pool
    );
    log::info!("net: receive pool set up with {} chunks", plan.recv);
}

/// A message is handed to the library's send (the game thread or the network thread; atomics only).
fn on_send(r: &Registers) {
    if !WATCHING.load(Ordering::Relaxed) {
        return;
    }
    let connection = r.rcx as usize;
    let socket = peek::<usize>(connection + 0x18);
    if connection < 0x10000 || socket < 0x10000 {
        return;
    }
    // The library's own header: 10 bytes with an address (`+0x78`) or flag 8 (the fifth argument), else 1.
    let flags = peek::<u8>(r.rsp as usize + 0x28);
    let header = if peek::<usize>(connection + 0x78) != 0 || flags & 8 != 0 { 10 } else { 1 };
    let message = rules::chunks(r.r9 as u32, header, peek::<u32>(socket + 0x50));
    PEAK.fetch_max(peek::<u32>(connection + 0xF0).saturating_add(message), Ordering::Relaxed);
    PEAK_LIMIT.store(peek::<u32>(socket + 0x58), Ordering::Relaxed);
}

/// The game is closing a player's connection because the library refused a reliable message to it.
fn on_refused(r: &Registers) {
    if !crate::door_watch::take_line(&REFUSED_LINES, LINES_MAX, "send_budget: refused messages") {
        return;
    }
    // rdi = the session's member (its first word: the library's connection), bpl = the message type.
    let connection = peek::<usize>(r.rdi as usize);
    let socket = peek::<usize>(connection.wrapping_add(0x18));
    let (used, limit) = if connection < 0x10000 || socket < 0x10000 {
        (0, 0)
    } else {
        (peek::<u32>(connection + 0xF0), peek::<u32>(socket + 0x58))
    };
    log::warn!("{}", refused_text(r.rbp as u8, peek::<u32>(r.rsp as usize + 0x68), used, limit));
}

/// The refused line (pure).
fn refused_text(kind: u8, len: u32, used: u32, limit: u32) -> String {
    let why = if limit == 0 {
        "; it had no connection any more"
    } else if used.saturating_add(rules::chunks(len, 1, rules::CHUNK)) <= limit {
        "; under its limit: the shared pool was empty"
    } else {
        ""
    };
    format!("send_budget: a reliable {kind:#04x} was REFUSED ({used} of {limit} chunks, {len} bytes{why}): the game closes this partner")
}

/// This game is about to run a world reset (net_watch, the game thread): its peak is watched from here.
pub(crate) fn world_reset() {
    if !WATCHING.swap(true, Ordering::Relaxed) {
        PEAK.store(0, Ordering::Relaxed);
    }
}

/// Every frame: the peak line of a world reset `age_ms` ago (resets closer than 2 s share one line).
pub(crate) fn tick(age_ms: Option<u64>) {
    if !WATCHING.load(Ordering::Relaxed) || age_ms.is_some_and(|ms| ms < rules::RESET_PEAK_MS) {
        return;
    }
    WATCHING.store(false, Ordering::Relaxed);
    let peak = PEAK.swap(0, Ordering::Relaxed);
    // Alone: nothing was sent.
    if peak != 0 && crate::door_watch::take_line(&PEAK_LINES, LINES_MAX, "send_budget: world reset peaks") {
        log::info!(
            "send_budget: peak {peak} of {} chunks in flight in the 2 s around a world reset",
            PEAK_LIMIT.load(Ordering::Relaxed)
        );
    }
}

/// For the member-left line: the age of this game's last world reset and the chunks a partner may have in flight.
pub(crate) fn left_text(reset_age_ms: Option<u64>) -> String {
    let reset = reset_age_ms.map_or("none yet".to_string(), |ms| format!("{ms} ms ago"));
    format!(" | last world reset {reset}, send limit {} chunks a partner", BUDGET.load(Ordering::Relaxed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_refused_line_names_what_was_full() {
        assert_eq!(
            refused_text(0x24, 40, 250, 250),
            "send_budget: a reliable 0x24 was REFUSED (250 of 250 chunks, 40 bytes): the game closes this partner"
        );
        assert!(refused_text(0x1a, 40, 200, 1228).contains("the shared pool was empty"));
        assert!(refused_text(0x1a, 40, 0, 0).contains("no connection"));
    }

    #[test]
    fn the_left_line_carries_the_reset_and_the_limit() {
        assert!(left_text(Some(210)).starts_with(" | last world reset 210 ms ago, send limit "));
        assert!(left_text(None).contains("none yet"));
    }

    /// Settings as the game leaves them for 6 players, in a buffer of our own. (No image base in a test: the network heap
    /// is not readable, so the pools stay and the limit alone grows.)
    #[test]
    fn the_settings_get_the_limit_in_place() {
        let mut settings = [0u32; 0x40];
        for (at, v) in [(SLOTS, 5), (CHUNK, 128), (POOL, 1280), (LIMIT, 256), (RECV_CHUNK, 128), (RECV, 2048)] {
            settings[at / 4] = v;
        }
        let before = settings;
        on_settings(settings.as_mut_ptr() as usize);
        assert_eq!(settings[LIMIT / 4], 640);
        settings[LIMIT / 4] = 256;
        assert_eq!(settings, before);
        on_settings(0);
    }
}
