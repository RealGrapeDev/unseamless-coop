//! Fork (2026-12-02): endings and the next journey (NG+) in a session. Owner's rules 7 and 8: "If the guest is in the
//! host world while they are completing the ending, then the guests world follows the host. Only if the guest was
//! there for it though." / "If the host decides to go into NG+ while the guest is there, then the guest follows the
//! NG+ rule."
//!
//! Static analysis of 2.7.2.0 (docs/PORT-2.7.2.0.md item 60): `MoveMapStep::_CheckEndingRequest` `0x140AFB7E0` runs
//! every frame; it reads the ending requests (event flags 20-24) and the next-journey request (30), acts on them only
//! when `[CSSessionManager+8]` is 0 (no session), and clears all six either way. A session the fork keeps alive would
//! lose the host's ending, credits and NG+ silently. So:
//!
//! - **host**, a request set in a session: the check is skipped (the flag stays set), the guests are told
//!   ([`KIND_ENDING`]), the session is left [`LEAVE_AFTER`] later, and the game's own check then runs the credits /
//!   the next journey as in single player;
//! - **guest**, told while in the host's world: the request is kept (`pending-ending.txt`, per character) and set in
//!   its own world once it is home, out of the session and settled; its own game then runs the same ending (and its
//!   own "begin the next journey?" answer) or NG+. A request the guest's own game sets in a session is dropped, as in
//!   vanilla. Ending flags are never shared as story flags (flag_sync).

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use eldenring::cs::{CSSessionManager, GameDataMan, LobbyState};
use ilhook::x64::{CallbackOption, HookFlags, Registers, hook_closure_retn};

/// Progress kind: the host's game set an ending / next-journey request (`id` = the flag).
pub const KIND_ENDING: u8 = 20;
const REQUESTS: [u32; 6] = [20, 21, 22, 23, 24, 30];
const NEXT_JOURNEY: u32 = 30;
const CHECK_OFFSET: usize = 0x1_40af_b7e0 - 0x1_4000_0000;
const CHECK_PROLOGUE: [u8; 16] =
    [0x48, 0x89, 0x5C, 0x24, 0x08, 0x55, 0x56, 0x57, 0x41, 0x54, 0x41, 0x55, 0x41, 0x56, 0x41, 0x57];
/// Time for the guests to get the message before the host leaves the session.
const LEAVE_AFTER: Duration = Duration::from_secs(5);
/// A leave that did not take is tried again after this.
const LEAVE_RETRY: Duration = Duration::from_secs(30);
/// The guest's own world must have been loaded and quiet this long before its request is set.
const HOME_SETTLE: Duration = Duration::from_secs(8);

static ARMED: AtomicBool = AtomicBool::new(false);
static BASE: AtomicUsize = AtomicUsize::new(0);

struct Hold {
    flag: u32,
    since: Instant,
    left_at: Option<Instant>,
}

/// The host's request held while its session closes.
static HOLD: Mutex<Option<Hold>> = Mutex::new(None);
/// Set by the hook (inside the game's step), acted on in [`tick`].
static LEAVE_WANTED: AtomicBool = AtomicBool::new(false);
static GUEST_DROP_LOGGED: AtomicBool = AtomicBool::new(false);
/// When this game was first seen home, out of a session, with a request pending.
static HOME_SINCE: Mutex<Option<Instant>> = Mutex::new(None);

pub fn is_request(id: u32) -> bool {
    REQUESTS.contains(&id)
}

fn what(flag: u32) -> &'static str {
    if flag == NEXT_JOURNEY { "the next journey (NG+)" } else { "an ending" }
}

fn peek<T: Copy + Default>(addr: usize) -> T {
    if addr < 0x10000 {
        return T::default();
    }
    // SAFETY: callers pass fields of live game singletons.
    unsafe { (addr as *const T).read_volatile() }
}

/// `[CSSessionManager+8]`: non-zero in a session (the check's own test).
fn session_word() -> u64 {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| peek::<u64>(s as *const CSSessionManager as usize + 8))
        .unwrap_or(0)
}

fn lobby() -> Option<LobbyState> {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state)
}

/// The first request flag that is on.
fn request_on() -> Option<u32> {
    REQUESTS.iter().copied().find(|&f| crate::flag_sync::read_flag(f) == Some(true))
}

/// Whether an ending / next-journey request is on right now (the host's create driver waits while one is).
/// False without the co-op modules: the flag reader's image base is 0 then.
pub(crate) fn requested() -> bool {
    crate::solo_rules::modules_installed() && request_on().is_some()
}

fn call_original(r: &Registers, ori: usize) -> u64 {
    // SAFETY: `ori` is ilhook's trampoline for `void(MoveMapStep*)`; extra arguments are inert.
    let ori_fn: extern "win64" fn(u64, u64, u64, u64) -> u64 = unsafe { std::mem::transmute(ori) };
    ori_fn(r.rcx, r.rdx, r.r8, r.r9)
}

fn gate_check(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let hold = catch_unwind(AssertUnwindSafe(|| {
        // 2026-12-04: an ending on the host closes its world, session or not (the create driver must not make a
        // new session in the middle of the credits). An atomic and one log line; the hook then goes on as before.
        if crate::solo_rules::live(crate::solo_rules::Live::SessionRepeat)
            && crate::session_flow::role() == crate::session_flow::Role::Host
            && request_on().is_some()
        {
            crate::session_flow::close_world("ending");
        }
        if session_word() == 0 {
            return false;
        }
        let Some(flag) = request_on() else {
            return false;
        };
        let host = lobby() == Some(LobbyState::Host) && crate::flag_sync::this_world_type() == 0;
        if !host {
            if !GUEST_DROP_LOGGED.swap(true, Ordering::Relaxed) {
                log::info!("ending: this guest's own game set request {flag} in a session — dropped, as in vanilla");
            }
            return false;
        }
        let mut held = HOLD.lock().unwrap_or_else(|e| e.into_inner());
        if held.as_ref().map(|h| h.flag) != Some(flag) {
            log::info!("ending: the host's game set request {flag} ({}) in a session — held; the guests follow", what(flag));
            crate::progress::report(KIND_ENDING, flag, crate::flag_sync::own_name());
            crate::coop_messages::show(&format!("{} — the co-op session closes in a few seconds", capital(what(flag))));
            *held = Some(Hold { flag, since: Instant::now(), left_at: None });
        }
        if let Some(h) = held.as_mut() {
            let due = match h.left_at {
                None => h.since.elapsed() >= LEAVE_AFTER,
                Some(at) => at.elapsed() >= LEAVE_RETRY,
            };
            if due {
                h.left_at = Some(Instant::now());
                LEAVE_WANTED.store(true, Ordering::Relaxed);
            }
        }
        true
    }))
    .unwrap_or(false);
    if hold {
        return 0;
    }
    call_original(r, ori) as usize
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

fn pending_file() -> Option<std::path::PathBuf> {
    Some(crate::logger::active_log_dir()?.parent()?.join("pending-ending.txt"))
}

/// A guest's game: the host's game set an ending / next-journey request while this player was in its world.
pub fn on_host_ending(flag: u32, who: &str) {
    if !is_request(flag) {
        return;
    }
    let here = lobby() == Some(LobbyState::Client) && crate::flag_sync::this_world_type() != 0;
    if !here {
        log::info!("ending: {who} reached {} (request {flag}); this player was not in their world — not followed", what(flag));
        return;
    }
    let name = crate::flag_sync::own_name();
    if let Some(path) = pending_file() {
        let _ = std::fs::write(&path, format!("{flag}\t{name}\n"));
    }
    log::info!("ending: {who} reached {} (request {flag}) with this player there — this world follows once home", what(flag));
    crate::coop_messages::show(&format!("{who} reached {} — your world follows when you are home", what(flag)));
}

/// The pending request for this character, if any.
fn pending() -> Option<u32> {
    let text = std::fs::read_to_string(pending_file()?).ok()?;
    let name = crate::flag_sync::own_name();
    text.lines().find_map(|l| {
        let mut parts = l.split('\t');
        let flag = parts.next()?.trim().parse::<u32>().ok()?;
        (parts.next().map(str::trim) == Some(name.as_str()) && is_request(flag)).then_some(flag)
    })
}

/// Per frame on the game thread.
pub fn tick() {
    if !ARMED.load(Ordering::Relaxed) {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if LEAVE_WANTED.swap(false, Ordering::Relaxed) && session_word() != 0 {
            log::info!("ending: leaving the co-op session so this game's ending / next journey can run");
            crate::features::session_actions::leave_session_now("ending");
        }
        if session_word() == 0 && HOLD.lock().map(|mut h| h.take()).ok().flatten().is_some() {
            log::info!("ending: out of the session — the game's own ending check takes the request now");
        }
        guest_follow();
    }));
}

fn guest_follow() {
    let home = lobby() == Some(LobbyState::None)
        && session_word() == 0
        && crate::flag_sync::this_world_type() == 0
        && crate::sdk::with_active_main_player(|_| ()).is_some();
    let mut since = HOME_SINCE.lock().unwrap_or_else(|e| e.into_inner());
    if !home {
        *since = None;
        return;
    }
    let at = *since.get_or_insert_with(Instant::now);
    if at.elapsed() < HOME_SETTLE {
        return;
    }
    let Some(flag) = pending() else {
        return;
    };
    // GameDataMan+0x139: the host's NG level still swapped in (the save would keep the wrong one).
    let swapped = crate::sdk::with_instance::<GameDataMan, _>(|g| peek::<u8>(g as *const GameDataMan as usize + 0x139))
        .unwrap_or(1);
    if swapped != 0 {
        return;
    }
    if let Some(path) = pending_file() {
        let _ = std::fs::remove_file(path);
    }
    if crate::flag_sync::write_flag(flag, true) {
        log::info!("ending: home — set request {flag}: this world follows the host's {}", what(flag));
    } else {
        log::warn!("ending: home — could not set request {flag}");
    }
}

pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    let site = base + CHECK_OFFSET;
    // SAFETY: a read of the mapped image's .text at a charted function entry.
    let seen: Vec<u8> = (0..CHECK_PROLOGUE.len()).map(|i| unsafe { ((site + i) as *const u8).read_volatile() }).collect();
    if seen != CHECK_PROLOGUE {
        log::warn!("ending: the ending check at {site:#x} reads {seen:02x?}, expected {CHECK_PROLOGUE:02x?}; not hooked");
        return;
    }
    // SAFETY: a byte-verified entry (push/mov only in the stolen bytes); the body calls the original or returns.
    match unsafe { hook_closure_retn(site, gate_check, CallbackOption::None, HookFlags::empty()) } {
        Ok(h) => {
            std::mem::forget(h);
            ARMED.store(true, Ordering::Relaxed);
            log::info!("ending: the ending check hooked at {site:#x}");
        }
        Err(e) => log::error!("ending: hooking the ending check failed: {e:?}"),
    }
}
