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
use ilhook::x64::{CallbackOption, HookFlags, Registers};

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
/// docs/plans/2026-12-09/07 decision 1 (PORT item 164): the game's own NPC-summon texts a guest gets (the touch's 4058
/// "Summoning another cooperator..." and the "summoned as a cooperator" row) go through the same queue entry as every
/// other co-op message (research R4: caller rva 0x812331 for all of them in build 25's logs), so they are let through
/// by a window sign_watch opens.
///
/// docs/plans/2026-12-09b/04 (PORT item 173): build 26 kept one window and only the guest opened it, so the host hid both
/// texts of a guest's NPC summon (and a later window replaced an open one). Now up to [`WINDOWS_MAX`] windows are open at
/// once, (until, why) each, opened on both games (net_trace's 4058 on the host, sign_watch's summons and a summoned
/// NPC's death); a hidden message spends the open window that ends soonest. Research (static, 2.7.2.0): every co-op
/// message reaches the queue from `0x1408122D0`, which passes the menu manager (rcx), the priority (rdx), the force byte
/// (r8), the MenuString (r9) and a constant flag on the stack: no FMG row id reaches the hook (stop rule: the
/// soonest-ending list, no row keys). The priority is logged with each row message.
static LET_THROUGH: Mutex<Vec<(std::time::Instant, &'static str)>> = Mutex::new(Vec::new());
/// Windows open at once at most (a fifth replaces the one that ends soonest).
pub(crate) const WINDOWS_MAX: usize = 4;
/// "window opened" lines this session.
static WINDOW_LINES: AtomicU32 = AtomicU32::new(0);
const WINDOW_LINES_MAX: u32 = 200;

/// Let one more game message through the filter if it comes within `window` (game thread; sign_watch's guest touch, its
/// "summoned" answer, the host's summon for a guest, a summoned NPC's death; net_trace's 4058 on the host).
pub(crate) fn let_next_through(window: std::time::Duration, why: &'static str) {
    let now = std::time::Instant::now();
    let Some(open) = LET_THROUGH.try_lock().ok().map(|mut w| open_window(&mut w, now, now + window, why)) else { return };
    if WINDOW_LINES.fetch_add(1, Ordering::Relaxed) < WINDOW_LINES_MAX {
        log::info!("coop_messages: window opened {why} ({open} open)");
    }
}

/// Open one window (pure): expired windows go first; a full list drops the one that ends soonest. Returns how many are
/// open now.
fn open_window(windows: &mut Vec<(std::time::Instant, &'static str)>, now: std::time::Instant, until: std::time::Instant, why: &'static str) -> usize {
    windows.retain(|(end, _)| now <= *end);
    if windows.len() >= WINDOWS_MAX
        && let Some(at) = windows.iter().enumerate().min_by_key(|(_, (end, _))| *end).map(|(at, _)| at)
    {
        windows.remove(at);
    }
    windows.push((until, why));
    windows.len()
}

/// Spend a window on one message that would be hidden (pure): the open window that ends soonest; why it was let
/// through. None: no window open.
fn spend_window(windows: &mut Vec<(std::time::Instant, &'static str)>, now: std::time::Instant) -> Option<&'static str> {
    windows.retain(|(end, _)| now <= *end);
    let at = windows.iter().enumerate().min_by_key(|(_, (end, _))| *end).map(|(at, _)| at)?;
    Some(windows.remove(at).1)
}

/// Spend an open window on this message, if one is open: why it was let through.
fn take_window() -> Option<&'static str> {
    let mut w = LET_THROUGH.try_lock().ok()?;
    spend_window(&mut w, std::time::Instant::now())
}

fn peek<T: Copy + Default>(addr: usize) -> T {
    if addr < 0x10000 {
        return T::default();
    }
    // SAFETY: callers pass fields of live game objects.
    unsafe { (addr as *const T).read_volatile() }
}

fn code_reads(site: usize, expected: &[u8]) -> bool {
    // The game's bytes, read through every hook and patch this mod placed (spec 07, PORT item 149).
    crate::patch::code_matches(site, expected)
}

/// Whether this game is in any session lobby state (hosting or joined).
pub(crate) fn in_any_session() -> bool {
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

/// For a profiling session, in which this module's hooks are not placed: only [`show`] can work (it checks the bytes of
/// the functions it calls itself).
#[cfg(feature = "profile-session")]
pub fn show_only(base: usize) {
    BASE.store(base, Ordering::Relaxed);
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
        match unsafe { crate::hook::place_retn(name, site, body, CallbackOption::None, HookFlags::empty()) } {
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

/// Log the message, and decide whether to drop it (`prio`: the row queue's priority, rdx; None for the fixed queue).
fn drop_it(r: &Registers, ms: usize, which: &str, prio: Option<u16>) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        if OWN.load(Ordering::Relaxed) {
            return false;
        }
        let session = in_any_session();
        let base = BASE.load(Ordering::Relaxed);
        let caller = if r.rsp != 0 { peek::<usize>(r.rsp as usize).wrapping_sub(base) } else { 0 };
        // 2026-12-04: also for 10 s after a session ended (the game's own "returning to your world" lines come
        // right after the lobby state went back to None; session_flow says what happened in its own words).
        let just_ended = crate::solo_rules::live(crate::solo_rules::Live::SessionFlow)
            && crate::session_flow::ended_within(std::time::Duration::from_secs(10));
        let hide = (session || just_ended) && crate::solo_rules::live_hide_coop_messages();
        // Spec 2026-12-09/07, 2026-12-09b/04: an open window lets one game text through (the soonest-ending window).
        let through = if hide { take_window() } else { None };
        let hide = hide && through.is_none();
        if LOGS.fetch_add(1, Ordering::Relaxed) < 500 {
            log::info!(
                "coop message ({which}{}, caller rva {caller:#x}, in session {session}){}{}: {}",
                prio.map_or_else(String::new, |p| format!(" prio {p:#x}")),
                if hide { " — hidden" } else { "" },
                // No row id reaches the queue (research, PORT item 173): `row ?`.
                through.map_or_else(String::new, |why| format!(" — let through ({why}) row ?")),
                menu_string_text(ms)
            );
        }
        hide
    }))
    .unwrap_or(false)
}

/// The trampoline type [`call_original`] calls: rcx, rdx, r8, r9 and the queue's one stack argument.
type OriginalFn = extern "win64" fn(u64, u64, u64, u64, u64) -> u64;
/// The arguments [`call_original`] forwards, for both queue rows of `hook::RETN_ARITY` (PORT item 107).
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const CALL_ORIGINAL_FORWARDS: usize = <OriginalFn as crate::hook::Arity>::ARGS;

fn call_original(r: &Registers, ori: usize) -> u64 {
    let a5 = if r.rsp != 0 { peek::<u64>(r.rsp as usize + 0x28) } else { 0 };
    // SAFETY: `ori` is ilhook's trampoline; the fifth (stack) argument is forwarded.
    let f: OriginalFn = unsafe { std::mem::transmute(ori) };
    f(r.rcx, r.rdx, r.r8, r.r9, a5)
}

fn gate_queue_prio(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    if drop_it(r, r.r9 as usize, "row", Some(r.rdx as u16)) {
        return 0;
    }
    call_original(r, ori) as usize
}

fn gate_queue_fixed(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    if drop_it(r, r.rdx as usize, "fixed", None) {
        return 0;
    }
    call_original(r, ori) as usize
}

/// Whether [`show`] can reach the game's message queue at all: the image base is known (first, so no code is
/// read at `0 + offset`) and both game functions still start with the bytes they were charted with. A caller
/// that would retry a refused message asks this first: `false` is final for the process, a refusal is not.
pub fn can_show() -> bool {
    cannot_show(BASE.load(Ordering::Relaxed)).is_none()
}

/// Why a message cannot be queued, if it cannot ([`show`] and [`can_show`] share this one test).
fn cannot_show(base: usize) -> Option<&'static str> {
    if base == 0 {
        Some("the co-op modules are not installed")
    } else if !code_reads(base + SHOW_OFFSET, &SHOW_PROLOGUE) {
        Some("the message call does not read as expected")
    } else if !code_reads(base + MENU_STRING_OFFSET, &MENU_STRING_PROLOGUE) {
        Some("the message text builder does not read as expected")
    } else {
        None
    }
}

/// Queue our own message (game thread). The queue keeps the text pointer, so the text and the
/// MenuString are leaked on purpose (one small allocation per message).
///
/// Returns whether the game's queue took it: `0x1408122D0` returns the queue's answer in `al`, and 0 when the
/// menu manager does not exist (static analysis of 2.7.2.0, docs/PORT-2.7.2.0.md). It needs the image base (set
/// by [`install`], which only runs with the co-op modules: without it this would read code at `0 + offset`)
/// and the two functions' own bytes; it does not need this module's hooks on the queue ([`ARMED`]), which only
/// hide the game's messages.
pub fn show(text: &str) -> bool {
    show_logged_as(text, text)
}

/// [`show`] for a text the log must not repeat as it is: `text` goes on screen, `log_text` into this
/// function's two log lines. The join announcement carries the guest's Steam persona name, which no log
/// sink could recognise; its log line names the guest by tag (docs/plans/2026-12-04/03-log-privacy.md).
pub fn show_logged_as(text: &str, log_text: &str) -> bool {
    let base = BASE.load(Ordering::Relaxed);
    let (show_fn, make_fn) = (base + SHOW_OFFSET, base + MENU_STRING_OFFSET);
    if let Some(why) = cannot_show(base) {
        log::warn!("coop_messages: not shown ({why}): {log_text}");
        return false;
    }
    let wide: &'static [u16] = Box::leak(text.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>().into_boxed_slice());
    let ms: &'static mut [u8; 0x40] = Box::leak(Box::new([0u8; 0x40]));
    OWN.store(true, Ordering::Relaxed);
    // SAFETY: byte-checked game functions on the game thread: build a MenuString over our text, then
    // queue it the way the game's own callers do (priority, force, &MenuString, kind 0).
    let queued = unsafe {
        std::mem::transmute::<usize, extern "win64" fn(*mut u8, *const u16)>(make_fn)(ms.as_mut_ptr(), wide.as_ptr());
        std::mem::transmute::<usize, extern "win64" fn(u16, u8, *mut u8, u8) -> u8>(show_fn)(OWN_PRIORITY, 1, ms.as_mut_ptr(), 0)
    } != 0;
    OWN.store(false, Ordering::Relaxed);
    log::info!("coop_messages: shown (queued={queued}): {log_text}");
    queued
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
            show_logged_as(
                &format!("{who} has joined your Unseamless session"),
                &format!("{} has joined your Unseamless session", unseamless_core::diagnostics::peer_tag(id)),
            );
        }
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// docs/plans/2026-12-09/07 decision 1: a window lets one hidden message through, only before its end.
    #[test]
    fn a_summon_window_lets_one_message_through_in_time() {
        let t0 = std::time::Instant::now();
        let until = t0 + std::time::Duration::from_secs(1);
        let mut w = Vec::new();
        assert_eq!(open_window(&mut w, t0, until, "x"), 1);
        assert_eq!(spend_window(&mut w.clone(), until), Some("x"), "at its end");
        assert_eq!(spend_window(&mut w.clone(), until + std::time::Duration::from_millis(1)), None, "too late");
        assert_eq!(spend_window(&mut w, t0), Some("x"));
        assert_eq!(spend_window(&mut w, t0), None, "spent");
    }

    /// docs/plans/2026-12-09b/04 decision 1 (build 26 live: the host's 4058 came 15 ms before the summon request once and
    /// 35 ms after it once): two windows opened in either order let two messages through, the soonest-ending first, and
    /// a third is hidden; a window expires; a fifth replaces the soonest-ending.
    #[test]
    fn two_windows_let_two_messages_through_in_either_order() {
        let ms = std::time::Duration::from_millis;
        let t0 = std::time::Instant::now();
        for order in [[("touch", ms(1000)), ("summoned", ms(30_000))], [("summoned", ms(30_000)), ("touch", ms(1000))]] {
            let mut w = Vec::new();
            for (why, len) in order {
                open_window(&mut w, t0, t0 + len, why);
            }
            assert_eq!(spend_window(&mut w, t0 + ms(10)), Some("touch"), "the soonest-ending first");
            assert_eq!(spend_window(&mut w, t0 + ms(10_000)), Some("summoned"));
            assert_eq!(spend_window(&mut w, t0 + ms(10_000)), None, "a third is hidden");
        }
        let mut w = Vec::new();
        open_window(&mut w, t0, t0 + ms(1000), "touch");
        open_window(&mut w, t0, t0 + ms(30_000), "summoned");
        assert_eq!(spend_window(&mut w, t0 + ms(2000)), Some("summoned"), "the touch window expired");
        let mut w = Vec::new();
        for k in 0..WINDOWS_MAX as u64 {
            open_window(&mut w, t0, t0 + ms(1000 + k), "old");
        }
        assert_eq!(open_window(&mut w, t0, t0 + ms(5000), "new"), WINDOWS_MAX);
        assert!(!w.iter().any(|(end, _)| *end == t0 + ms(1000)), "the soonest-ending went");
        assert!(w.iter().any(|(_, why)| *why == "new"));
    }
}
