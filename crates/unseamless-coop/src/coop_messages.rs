//! Fork (2026-12-01): the vanilla co-op messages (owner: "remove the you are being summoned, and the you
//! have been summoned to defeat the boss message ... change the message for the host to 'Player has
//! joined your Unseamless session'"). Static analysis of 2.7.2.0: every multiplayer message goes into
//! CSFeMan's summon-message queue through `0x14076F640(feman, prio, force, MenuString*, flag)` or
//! `0x14076F5C0(feman, MenuString*, flag)` (text from the NetworkMessage FMG; rows of NetworkMsgParam).
//! In any session lobby state these are logged and dropped (live switch `hide_coop_messages`), and the
//! host queues its own "<name> has joined your Unseamless session" through `0x1408122D0(prio, force,
//! MenuString*, 0)` with a MenuString built by `0x140676BA0(out, text)`.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

use eldenring::cs::{CSSessionManager, LobbyState};
use ilhook::x64::{CallbackOption, HookFlags, Registers, hook_closure_retn};

const QUEUE_OFFSET: usize = 0x1_4076_f640 - 0x1_4000_0000;
const QUEUE_FIXED_OFFSET: usize = 0x1_4076_f5c0 - 0x1_4000_0000;
const QUEUE_PROLOGUE: [u8; 18] =
    [0x40, 0x53, 0x48, 0x81, 0xEC, 0xA0, 0x00, 0x00, 0x00, 0x48, 0xC7, 0x44, 0x24, 0x30, 0xFE, 0xFF, 0xFF, 0xFF];
const SHOW_OFFSET: usize = 0x1_4081_22d0 - 0x1_4000_0000;
const SHOW_PROLOGUE: [u8; 8] = [0x48, 0x83, 0xEC, 0x38, 0x44, 0x0F, 0xB7, 0xD1];
const MENU_STRING_OFFSET: usize = 0x1_4067_6ba0 - 0x1_4000_0000;
const MENU_STRING_PROLOGUE: [u8; 10] = [0x48, 0x89, 0x4C, 0x24, 0x08, 0x57, 0x48, 0x83, 0xEC, 0x30];
/// The queue's fixed priority (0x63) for our own message.
const OWN_PRIORITY: u16 = 0x63;

static BASE: AtomicUsize = AtomicUsize::new(0);
static ARMED: AtomicBool = AtomicBool::new(false);
/// Set while this module queues its own message (so it is not dropped).
static OWN: AtomicBool = AtomicBool::new(false);
static LOGS: AtomicU32 = AtomicU32::new(0);
/// Steam ids of the guests already announced in this session.
static ANNOUNCED: Mutex<Vec<u64>> = Mutex::new(Vec::new());

fn peek<T: Copy + Default>(addr: usize) -> T {
    if addr < 0x10000 {
        return T::default();
    }
    // SAFETY: callers pass fields of live game objects.
    unsafe { (addr as *const T).read_volatile() }
}

fn code_reads(site: usize, expected: &[u8]) -> bool {
    // SAFETY: reads of the mapped image's .text at charted function entries.
    (0..expected.len()).all(|i| unsafe { ((site + i) as *const u8).read_volatile() } == expected[i])
}

fn any_session() -> bool {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state != LobbyState::None)
        .unwrap_or(false)
}

/// A MenuString's text: its static pointer (`+0`), else its DLString (`+8`; capacity at `+0x28`, the
/// text inline at `+0x10` when the capacity is under 8, else pointed to from `+0x10`).
fn menu_string_text(ms: usize) -> String {
    if ms < 0x10000 {
        return String::new();
    }
    let mut p = peek::<usize>(ms);
    if p < 0x10000 {
        let cap = peek::<usize>(ms + 0x28);
        p = if cap < 8 { ms + 0x10 } else { peek::<usize>(ms + 0x10) };
    }
    let mut out = Vec::new();
    for i in 0..256 {
        let c = peek::<u16>(p + i * 2);
        if c == 0 {
            break;
        }
        out.push(c);
    }
    String::from_utf16_lossy(&out)
}

pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    type Body = fn(*mut Registers, usize) -> usize;
    let hooks: [(&str, usize, Body); 2] = [
        ("co-op message queue (row)", base + QUEUE_OFFSET, gate_queue_prio),
        ("co-op message queue (fixed)", base + QUEUE_FIXED_OFFSET, gate_queue_fixed),
    ];
    let mut ok = true;
    for (name, site, body) in hooks {
        if !code_reads(site, &QUEUE_PROLOGUE) {
            log::warn!("coop_messages: {name} at {site:#x} moved; not hooked");
            ok = false;
            continue;
        }
        // SAFETY: a byte-verified function entry; the body forwards to the original unless it drops.
        match unsafe { hook_closure_retn(site, body, CallbackOption::None, HookFlags::empty()) } {
            Ok(h) => {
                std::mem::forget(h);
                log::info!("coop_messages: {name} hooked at {site:#x}");
            }
            Err(e) => {
                log::error!("coop_messages: hooking {name} failed: {e:?}");
                ok = false;
            }
        }
    }
    ARMED.store(ok, Ordering::Relaxed);
}

/// Log the message, and decide whether to drop it.
fn drop_it(r: &Registers, ms: usize, which: &str) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        if OWN.load(Ordering::Relaxed) {
            return false;
        }
        let session = any_session();
        let base = BASE.load(Ordering::Relaxed);
        let caller = if r.rsp != 0 { peek::<usize>(r.rsp as usize).wrapping_sub(base) } else { 0 };
        let hide = session && crate::solo_rules::live_hide_coop_messages();
        if LOGS.fetch_add(1, Ordering::Relaxed) < 500 {
            log::info!(
                "coop message ({which}, caller rva {caller:#x}, in session {session}){}: {}",
                if hide { " — hidden" } else { "" },
                menu_string_text(ms)
            );
        }
        hide
    }))
    .unwrap_or(false)
}

fn call_original(r: &Registers, ori: usize) -> u64 {
    let a5 = if r.rsp != 0 { peek::<u64>(r.rsp as usize + 0x28) } else { 0 };
    // SAFETY: `ori` is ilhook's trampoline; the fifth (stack) argument is forwarded.
    let f: extern "win64" fn(u64, u64, u64, u64, u64) -> u64 = unsafe { std::mem::transmute(ori) };
    f(r.rcx, r.rdx, r.r8, r.r9, a5)
}

fn gate_queue_prio(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    if drop_it(r, r.r9 as usize, "row") {
        return 0;
    }
    call_original(r, ori) as usize
}

fn gate_queue_fixed(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    if drop_it(r, r.rdx as usize, "fixed") {
        return 0;
    }
    call_original(r, ori) as usize
}

/// Queue our own message (game thread). The queue keeps the text pointer, so the text and the
/// MenuString are leaked on purpose (one small allocation per message).
pub fn show(text: &str) {
    let base = BASE.load(Ordering::Relaxed);
    let (show_fn, make_fn) = (base + SHOW_OFFSET, base + MENU_STRING_OFFSET);
    if !ARMED.load(Ordering::Relaxed) || !code_reads(show_fn, &SHOW_PROLOGUE) || !code_reads(make_fn, &MENU_STRING_PROLOGUE) {
        log::info!("coop_messages: (not shown on screen) {text}");
        return;
    }
    let wide: &'static [u16] = Box::leak(text.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>().into_boxed_slice());
    let ms: &'static mut [u8; 0x40] = Box::leak(Box::new([0u8; 0x40]));
    OWN.store(true, Ordering::Relaxed);
    // SAFETY: byte-checked game functions on the game thread: build a MenuString over our text, then
    // queue it the way the game's own callers do (priority, force, &MenuString, kind 0).
    unsafe {
        std::mem::transmute::<usize, extern "win64" fn(*mut u8, *const u16)>(make_fn)(ms.as_mut_ptr(), wide.as_ptr());
        std::mem::transmute::<usize, extern "win64" fn(u16, u8, *mut u8, u8)>(show_fn)(OWN_PRIORITY, 1, ms.as_mut_ptr(), 0);
    }
    OWN.store(false, Ordering::Relaxed);
    log::info!("coop_messages: shown: {text}");
}

static TICKS: AtomicU32 = AtomicU32::new(0);

/// Host, ~2x a second: announce each guest that appeared in the session.
pub fn tick() {
    if !ARMED.load(Ordering::Relaxed) || !TICKS.fetch_add(1, Ordering::Relaxed).is_multiple_of(30) {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let Some((lobby, guests)) = crate::sdk::with_instance::<CSSessionManager, _>(|s| {
            let guests: Vec<(u64, String)> = s
                .players
                .iter()
                .filter(|p| !p.is_local_player)
                .map(|p| {
                    let units = &p.base.steam_name.bytes;
                    let len = units.iter().position(|c| *c == 0).unwrap_or(units.len());
                    (p.base.steam_id, String::from_utf16_lossy(&units[..len]))
                })
                .collect();
            (crate::session::read(s).lobby_state, guests)
        }) else {
            return;
        };
        let Ok(mut announced) = ANNOUNCED.lock() else { return };
        if lobby != LobbyState::Host {
            announced.clear();
            return;
        }
        announced.retain(|id| guests.iter().any(|(g, _)| g == id));
        for (id, name) in guests {
            if announced.contains(&id) {
                continue;
            }
            announced.push(id);
            let who = if name.trim().is_empty() { "A player".to_string() } else { name };
            show(&format!("{who} has joined your Unseamless session"));
        }
    }));
}
