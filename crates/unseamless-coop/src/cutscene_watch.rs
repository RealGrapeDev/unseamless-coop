//! Fork (2026-12-02): cutscenes in a session — what happened, and no black screen that outlives them.
//! Run 33: the host's first Melina scene; the guest "was trying to start the cutscene" and stayed on a
//! black screen; ~15 s later its game left the session (a transport deadline in the network library,
//! not the cutscene code).
//!
//! Static analysis of 2.7.2.0 (read-only): vanilla already plays the host's cutscenes on the guests and
//! only the host can skip. The EMEVD cutscene instructions (bank 2002, `0x140573960`) on the host (lobby
//! 3) play locally and send packet 0x68 (`0x140CA39A0`; event id, cutscene id at +0xC) to the members; on
//! a guest (lobby 6) the event waits (no timeout) until 0x68 comes, and a 0x68 for no waiting event plays
//! the cutscene id directly (`0x1405F4CD0`). Skips: the skip key calls `0x140A9E5D0`; in a session only the
//! host's skip is acted on and sent (0x39), and the end is sent (0x66). The cutscene manager is
//! `[[0x143D75AE8]+8]`, +0x14C bit 0 = playing; fades are CSFade's plates.
//!
//! This module (live switch `cutscene_watch`):
//! - logs the cutscene plays, the host's sends and every skip request (log-only hooks), and the
//!   manager's state bits on change;
//! - a fade plate fully black for [`BLACK_LIMIT`] while no cutscene plays and this game's player is in the
//!   world (in a session) is faded back in, once per [`RESCUE_EVERY`].

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use eldenring::cs::{CSFade, CSSessionManager, LobbyState, WorldChrMan};
use fromsoftware_shared::Subclass;
use ilhook::x64::{CallbackOption, HookFlags, Registers, hook_closure_jmp_back};

const BLACK_LIMIT: Duration = Duration::from_secs(10);
const RESCUE_EVERY: Duration = Duration::from_secs(30);
const LOG_MAX: u32 = 300;

const REMO_OFFSET: usize = 0x1_43d7_5ae8 - 0x1_4000_0000;
const PLAY_OFFSET: usize = 0x1_405f_4cd0 - 0x1_4000_0000;
const PLAY_PROLOGUE: [u8; 11] = [0x40, 0x53, 0x56, 0x57, 0x48, 0x81, 0xEC, 0xC0, 0x04, 0x00, 0x00];
const CUTSCENE_SEND_OFFSET: usize = 0x1_40ca_39a0 - 0x1_4000_0000;
const CUTSCENE_SEND_PROLOGUE: [u8; 15] = [0x48, 0x89, 0x5C, 0x24, 0x08, 0x48, 0x89, 0x74, 0x24, 0x10, 0x57, 0x48, 0x83, 0xEC, 0x30];
const SKIP_OFFSET: usize = 0x1_40a9_e5d0 - 0x1_4000_0000;
const SKIP_PROLOGUE: [u8; 13] = [0x48, 0x83, 0xEC, 0x38, 0x48, 0xC7, 0x44, 0x24, 0x20, 0xFE, 0xFF, 0xFF, 0xFF];

static BASE: AtomicUsize = AtomicUsize::new(0);
static LOGS: AtomicU32 = AtomicU32::new(0);
static LAST_BITS: AtomicU32 = AtomicU32::new(u32::MAX);

struct Watch {
    black_since: [Option<Instant>; 9],
    last_rescue: Option<Instant>,
}
static WATCH: Mutex<Watch> = Mutex::new(Watch { black_since: [None; 9], last_rescue: None });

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

fn lobby() -> Option<LobbyState> {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state)
}

/// In a session and in the world (protocol 6, not joining or reloading).
fn in_session_ingame() -> bool {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| {
        let l = crate::session::read(s).lobby_state;
        matches!(l, LobbyState::Host | LobbyState::Client) && peek::<u32>(s as *const CSSessionManager as usize + 0x10) == 6
    })
    .unwrap_or(false)
}

fn log_limited(args: std::fmt::Arguments) {
    if LOGS.fetch_add(1, Ordering::Relaxed) < LOG_MAX {
        log::info!("cutscene: {args}");
    }
}

fn log_play(regs: *mut Registers) {
    // SAFETY: ilhook's saved registers (read only).
    let r = unsafe { &*regs };
    log_limited(format_args!(
        "play request (0x1405F4CD0) rcx={:#x} edx={} r8={:#x} r9={:#x} lobby {:?}",
        r.rcx,
        r.rdx as i32,
        r.r8,
        r.r9,
        lobby()
    ));
}

fn log_send(regs: *mut Registers) {
    // SAFETY: ilhook's saved registers (read only).
    let r = unsafe { &*regs };
    let p = r.rdx as usize;
    log_limited(format_args!(
        "host sends the cutscene to the guests (0x68): event {} cutscene {} (rcx={:#x})",
        peek::<u32>(p),
        peek::<i32>(p + 0xC),
        r.rcx
    ));
}

fn log_skip(_regs: *mut Registers) {
    log_limited(format_args!("skip requested (lobby {:?}; in a session only the host's skip counts)", lobby()));
}

/// A log-only hook: (name, site, expected entry bytes, body).
type LogHook = (&'static str, usize, &'static [u8], fn(*mut Registers));

pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    let hooks: [LogHook; 3] = [
        ("cutscene play", base + PLAY_OFFSET, &PLAY_PROLOGUE, log_play),
        ("cutscene send (0x68)", base + CUTSCENE_SEND_OFFSET, &CUTSCENE_SEND_PROLOGUE, log_send),
        ("cutscene skip request", base + SKIP_OFFSET, &SKIP_PROLOGUE, log_skip),
    ];
    for (name, site, bytes, body) in hooks {
        if !code_reads(site, bytes) {
            log::warn!("cutscene_watch: {name} at {site:#x} does not read as expected; not hooked");
            continue;
        }
        // SAFETY: a byte-checked function entry with no relative instructions in the stolen bytes; the
        // callback only reads registers and logs.
        let hook = unsafe {
            hook_closure_jmp_back(
                site,
                move |regs: *mut Registers| {
                    let _ = catch_unwind(AssertUnwindSafe(|| body(regs)));
                },
                CallbackOption::None,
                HookFlags::empty(),
            )
        };
        match hook {
            Ok(h) => {
                std::mem::forget(h);
                log::info!("cutscene_watch: {name} hooked at {site:#x}");
            }
            Err(e) => log::warn!("cutscene_watch: {name} hook failed: {e:?}"),
        }
    }
}

/// The cutscene manager's state bits (+0x14C), if it exists.
fn remo_bits() -> Option<u32> {
    let base = BASE.load(Ordering::Relaxed);
    if base == 0 {
        return None;
    }
    let man = peek::<usize>(peek::<usize>(base + REMO_OFFSET) + 8);
    (man >= 0x10000).then(|| peek::<u32>(man + 0x14c))
}

/// Whether a cutscene is playing on this game now (follow_host.rs). Unknown reads as not playing.
pub fn playing() -> bool {
    remo_bits().is_some_and(|b| b & 1 != 0)
}

/// The cutscene manager's state for other logs ("idle", "playing (0x..)", "unknown").
pub fn state_text() -> String {
    match remo_bits() {
        Some(b) if b & 1 != 0 => format!("playing ({b:#x})"),
        Some(b) => format!("idle ({b:#x})"),
        None => "unknown".to_string(),
    }
}

fn player_active() -> bool {
    crate::sdk::with_instance::<WorldChrMan, _>(|w| {
        w.main_player.as_ref().is_some_and(|p| p.superclass().chr_flags1c8.is_active())
    })
    .unwrap_or(false)
}

/// Every frame on the game thread.
pub fn tick() {
    let _ = catch_unwind(AssertUnwindSafe(watch));
}

fn watch() {
    if !crate::solo_rules::live_cutscene_watch() {
        return;
    }
    let bits = remo_bits();
    if let Some(b) = bits
        && LAST_BITS.swap(b, Ordering::Relaxed) != b
    {
        log_limited(format_args!("manager state {b:#x} (playing {}) lobby {:?}", b & 1, lobby()));
    }
    // Run 34: the rescue faded the guest's join load in; only normal play counts, and a black screen
    // restarts its clock whenever this game leaves it (loading, joining, the player not in the world).
    let calm = in_session_ingame() && player_active() && !bits.is_some_and(|b| b & 1 != 0);
    let Ok(mut w) = WATCH.try_lock() else { return };
    if !calm {
        w.black_since = [None; 9];
        return;
    }
    let mut rescue = None;
    let _ = crate::sdk::with_instance::<CSFade, _>(|fade| {
        for (i, plate) in fade.fade_plates.iter().enumerate() {
            if plate.as_ptr().is_null() {
                continue;
            }
            let black = plate.current_color.a >= 0.99 && plate.end_color.a >= 0.99;
            match (black, w.black_since[i]) {
                (true, None) => w.black_since[i] = Some(Instant::now()),
                (false, Some(t)) => {
                    if t.elapsed() >= Duration::from_secs(3) {
                        log_limited(format_args!("fade plate {i} back from black after {:.1} s", t.elapsed().as_secs_f32()));
                    }
                    w.black_since[i] = None;
                }
                (true, Some(t)) if t.elapsed() >= BLACK_LIMIT && w.last_rescue.is_none_or(|r| r.elapsed() >= RESCUE_EVERY) =>
                {
                    rescue = Some(i);
                }
                _ => {}
            }
        }
    });
    let Some(i) = rescue else { return };
    w.last_rescue = Some(Instant::now());
    w.black_since[i] = None;
    log::warn!("cutscene_watch: fade plate {i} black for 10 s in normal play with no cutscene playing; fading back in");
    let _ = crate::sdk::with_instance_mut::<CSFade, _>(|fade| {
        if !fade.fade_plates[i].as_ptr().is_null() {
            fade.fade_plates[i].fade_in(1.0);
        }
    });
}
