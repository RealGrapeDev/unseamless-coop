//! Fork (2026-12-07): a boss clear keeps the session (docs/plans/2026-12-07b/02-boss-clear-keeps-session.md, PORT item
//! 121; the pure decisions are `unseamless_core::boss_clear`). Build 22, SEAMLESS-TEST-9: after a boss kill the guest's
//! game ran the original game's "helper goes home" chain (its reward, its departure event, its return home); the host hid
//! the guest's character and stopped reading its character sync at the guest's departure event, and the link closed for an
//! empty receive pool about 34 s later.
//!
//! Static analysis of 2.7.2.0 (read-only; the chain is described in the core module):
//! - the return `BlockClear2_3` (`0x140598B70`) takes the event context in rdx and ends every path by clearing bits 0-1 of
//!   its +0x88; the Lua dispatcher ignores what it returns. Skipped here on a session guest in another's world: the
//!   context's two bits are cleared as the function would, nothing else runs (no GameMan+0xB28, no full recovery, no
//!   respawn-target change, no go-home, no leave);
//! - the departure `BlockClear_LeaveAction1` (`0x140598E70`) is a thunk: it loads the event id 0xFD3 and tail-jumps to the
//!   event sender `0x140592E90` -> `0x140595510` (event context in rcx), which queues the event on its own game (the
//!   context's +0x30) and sends it to the others only when the context's byte +0x73 is set. Its entry is hooked: on a
//!   session guest the byte is cleared for that one call and put back, so only the network copy is held back; the
//!   guest's own game still runs its copy (`BlockClear_LeaveAction2`'s local branch, entity 10001), as in build 22,
//!   where the guest walked again within half a second of it (review: R4 is not charted, so nothing may change there);
//! - the reward `BlockClear2_1` (`0x140598910`) is not hooked: its first bytes hold a relative call. Its done-mark
//!   (PartyMemberInfo+0x1A1) is sampled; no reader of it was found, so it is never put back.
//!
//! - build 25 (spec 2026-12-08 02, PORT item 144): every kill's `BlockClear2` also reaches, through the Lua thunk
//!   `0x140594130` and one jump, the session manager's "close to joiners" (`0x140CB16C0`, rcx the manager): it sets the
//!   manager's +0x18 and asks KickMember for every player entry whose +0xEA ("still arriving") is set. With +0x18 set the
//!   host's roster add kicks every later joiner, so a kept session stayed closed after a kill (build 24 live: the guest's
//!   rejoins were refused 159 ms after "joined"). Hooked (`boss_clear_joinable`): on the host of a kept session it is
//!   skipped while a player is still arriving (whom it would kick), else it runs and +0x18 gets its old value back.
//!
//! On every game in a session, a session member's departure event read from the network is answered as nothing
//! (net_trace's read hook asks [`drop_read`]): a guest on an older build cannot hide itself on the host.
//!
//! Probe (`boss_clear_watch`): for 30 s after each boss defeat (`boss_rules::BOSS_DEFEATS`), at most 3 windows a session,
//! one line a second: on the host each copy's draw bit, alphas, fade speed and fade bit, ChrCtrl+0xE8 bit 5, set entry
//! state, warp fade entry and the last reads of its 0x01 and 0x18 (net_trace); on a guest PIM+0x1A1/+0x1A2, GameMan+0xB28
//! +0xB29 +0xB59, GameDataMan+0x8C +0x8D, the guest's own fade marks that LeaveAction1's local copy writes (alpha +0x240,
//! fade speed +0x244, +0x1C7 bit 7, ChrCtrl+0xE8 bit 5; the +0x308 slot is not read: its layout is not charted), the item
//! dialog (item_popup.rs: current, the popup job, the replaced list, the item list, the item-get queue with its busy flag
//! and hold bit), the popup menu's yes/no dialog and whether a confirm press was seen (the pad through input.rs's XInput
//! capture, installed for this on a guest's first window when the overlay has not; the keyboard's E, Enter, Space and the
//! left mouse button while this game is in front) and whether the dialog closed after it. A kill counts once: the
//! partner's message for the same kill (it lands a few frames later) keeps the open window.
//!
//! Live switches `boss_clear_stays` (off: the hooks forward and write `would skip` / `would drop`) and `boss_clear_watch`.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use eldenring::cs::{CSSessionManager, LobbyState};
use ilhook::x64::{CallbackOption, HookFlags, Registers};
use unseamless_core::boss_clear::{DEPARTURE_IDS, Gate, Handler, Lobby, chain_gate, departure_drop};
use unseamless_core::diagnostics::peer_tag;

use crate::patch::field;

/// `BlockClear2_3`, the phantom's return home (a Lua event function).
const BOSS_RETURN_OFFSET: usize = 0x1_4059_8b70 - 0x1_4000_0000;
/// push rbx; sub rsp,20h; mov rbx,rdx; xor edx,edx; mov rcx,rbx (14 bytes, no relative instruction; a call follows).
const BOSS_RETURN_PROLOGUE: [u8; 14] = [0x40, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8B, 0xDA, 0x33, 0xD2, 0x48, 0x8B, 0xCB];
/// `BlockClear_LeaveAction1`, the departure event (a thunk into the event sender).
const BOSS_LEAVE_ACTION_OFFSET: usize = 0x1_4059_8e70 - 0x1_4000_0000;
/// mov rcx,rdx; xor r9d,r9d; mov edx,0FD3h; xor r8d,r8d (14 bytes, no relative instruction; the tail jump follows).
const BOSS_LEAVE_ACTION_PROLOGUE: [u8; 14] = [0x48, 0x8B, 0xCA, 0x45, 0x33, 0xC9, 0xBA, 0xD3, 0x0F, 0x00, 0x00, 0x45, 0x33, 0xC0];
/// Landmarks of the departure's send path (static, read-only): the thunk's tail jump to the event sender
/// `0x140592E90`, that sender's call of `0x140595510`, and in it the test of the context's network byte
/// (`cmp byte [rdi+0x73], 0; je`), with rdi the context (`mov rdi, rcx`).
const BOSS_LEAVE_JUMP_OFFSET: usize = 0x1_4059_8e7e - 0x1_4000_0000;
const BOSS_LEAVE_JUMP_PROLOGUE: [u8; 5] = [0xE9, 0x0D, 0xA0, 0xFF, 0xFF];
const BOSS_SEND_CALL_OFFSET: usize = 0x1_4059_2ea4 - 0x1_4000_0000;
const BOSS_SEND_CALL_PROLOGUE: [u8; 5] = [0xE8, 0x67, 0x26, 0x00, 0x00];
const BOSS_SEND_CONTEXT_OFFSET: usize = 0x1_4059_5539 - 0x1_4000_0000;
const BOSS_SEND_CONTEXT_PROLOGUE: [u8; 3] = [0x48, 0x8B, 0xF9];
const BOSS_SEND_NET_FLAG_OFFSET: usize = 0x1_4059_559f - 0x1_4000_0000;
const BOSS_SEND_NET_FLAG_PROLOGUE: [u8; 6] = [0x80, 0x7F, 0x73, 0x00, 0x74, 0x19];
/// The event context's network byte: set, the sender also sends the event as message 0x0e.
const CONTEXT_NET_FLAG: usize = 0x73;
/// The send path reads as the landmarks say (else the departure runs whole: build 22).
static SEND_PATH_OK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// GameMan's static pointer (its +0xD90 is PartyMemberInfo, +0xB28 the byte the return handler sets).
const BOSS_GAME_MAN_OFFSET: usize = 0x1_43d7_09a8 - 0x1_4000_0000;
/// GameDataMan's static pointer (its +0x8C is the byte the return handler sets first).
const BOSS_GAME_DATA_MAN_OFFSET: usize = 0x1_43d6_4fb8 - 0x1_4000_0000;
/// The return handler's own end step: `and dword [ctx+0x88], ~3`.
const CONTEXT_FLAGS: usize = 0x88;
/// The session manager's "close to joiners" (PORT item 144): sets its +0x18 and kicks every arriving player entry.
const CLOSE_TO_JOINERS_OFFSET: usize = 0x1_40cb_16c0 - 0x1_4000_0000;
/// push rbp; push rsi; push rdi; sub rsp,30h; mov qword [rsp+20h],-2 (17 bytes, no relative instruction).
const CLOSE_TO_JOINERS_PROLOGUE: [u8; 17] = [0x40, 0x55, 0x56, 0x57, 0x48, 0x83, 0xEC, 0x30, 0x48, 0xC7, 0x44, 0x24, 0x20, 0xFE, 0xFF, 0xFF, 0xFF];
/// The session manager's "closed to joiners" byte, and its player entries `[+0x78, +0x80)` of 0x100 bytes each (+0xE9 the
/// entry's own-player mark, +0xEA "still arriving").
pub(crate) const SM_CLOSED: usize = 0x18;
const SM_ENTRIES: usize = 0x78;
const SM_ENTRIES_END: usize = 0x80;
const ENTRY_SIZE: usize = 0x100;
const ENTRY_OWN: usize = 0xE9;
const ENTRY_ARRIVING: usize = 0xEA;
const ENTRIES_MAX: usize = 8;
const JOINABLE_LINES_MAX: u32 = 20;
static JOINABLE_LINES: AtomicU32 = AtomicU32::new(0);

/// The probe's window after a boss defeat, and its windows per session.
const WATCH_FOR: Duration = Duration::from_secs(30);
const WINDOWS_MAX: u32 = 3;
/// A defeat count change this soon after a window opened is the same kill (each game counts its own boss flag and the
/// partner's message for it: build 22 live, 58 ms and 228 ms apart).
const SAME_KILL: Duration = Duration::from_secs(5);
/// A boss counts as recent for stay_connected's reason this long after its defeat.
const RECENT: Duration = Duration::from_secs(30);
/// The pad's A button (XInput), the dialogs' confirm.
const PAD_A: u16 = 0x1000;
/// The keyboard and mouse confirms watched on a guest (virtual keys: E, Enter, Space, the left mouse button).
const CONFIRM_KEYS: [i32; 4] = [0x45, 0x0D, 0x20, 0x01];

static BASE: AtomicUsize = AtomicUsize::new(0);
const GATE_LINES_MAX: u32 = 40;
static GATE_LINES: AtomicU32 = AtomicU32::new(0);
const DROP_LINES_MAX: u32 = 100;
static DROP_LINES: AtomicU32 = AtomicU32::new(0);
const SAMPLE_LINES_MAX: u32 = 600;
static SAMPLE_LINES: AtomicU32 = AtomicU32::new(0);

/// The probe's state (game thread).
#[derive(Default)]
struct Watch {
    /// The defeat count last seen (None before the first tick).
    defeats: Option<u32>,
    windows: u32,
    /// The open window: when the defeat was seen and the next sample.
    open: Option<(Instant, Instant)>,
    press_seen: bool,
    /// Every pad button held at a frame since the last sample (None: no pad capture).
    pad_seen: Option<u16>,
    /// A confirm key held at a frame since the last sample.
    key_seen: bool,
    last_popup: Option<bool>,
    last_done_mark: Option<u8>,
}

static WATCH: Mutex<Option<Watch>> = Mutex::new(None);
/// When this game last saw a boss defeat (any switch; stay_connected's reason).
static LAST_BOSS: Mutex<Option<Instant>> = Mutex::new(None);
/// Spec 2026-12-11/03 revised: this game's last boss defeat on net_watch's monotonic clock (0: none this run), written
/// without a lock beside the defeat count it was seen at, so a reader never gets a new count with an old time.
static LAST_BOSS_MS: AtomicU64 = AtomicU64::new(0);
/// The defeat count this file's tick has seen (u32::MAX: not yet).
static SEEN_DEFEATS: AtomicU32 = AtomicU32::new(u32::MAX);
/// 2026-12-08 (docs/plans/2026-12-08/01, PORT item 143): the load and time of this guest's last phantom clear skip
/// (LeaveAction1 / BlockClear2_3 on a session guest), for boss_rules' death chain gate line (P1) and probe P5.
static PHANTOM_CLEAR: Mutex<Option<(u32, Instant)>> = Mutex::new(None);
/// Probe P5 was written for the load after this phantom clear's load (+ 1; 0 = none).
static P5_LOAD: AtomicU32 = AtomicU32::new(0);
/// P2 / P5 lines a session.
static OWNER_LINES: AtomicU32 = AtomicU32::new(0);
const OWNER_LINES_MAX: u32 = 20;

fn lobby_state() -> Option<LobbyState> {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state)
}

fn lobby() -> Lobby {
    match lobby_state() {
        Some(LobbyState::Host) => Lobby::Host,
        Some(LobbyState::Client) => Lobby::Client,
        _ => Lobby::None,
    }
}

/// The gate of `h` now: (with the switch as it is, with the switch on).
fn gates(h: Handler) -> (Gate, Gate) {
    let (lobby, remote) = (lobby(), crate::flag_sync::this_world_type() != 0);
    (chain_gate(crate::solo_rules::live_boss_clear_stays(), lobby, remote, h), chain_gate(true, lobby, remote, h))
}

fn caller_rva(ret: usize) -> usize {
    let base = BASE.load(Ordering::Relaxed);
    if base != 0 && ret > base { ret - base } else { 0 }
}

fn call_original(r: &Registers, ori: usize) -> usize {
    // SAFETY: ilhook's trampoline of a Lua event function `(state, event context, params)`, called with every register
    // argument it was given (the dispatcher passes three).
    let f: extern "win64" fn(u64, u64, u64, u64) -> u64 = unsafe { std::mem::transmute(ori) };
    f(r.rcx, r.rdx, r.r8, r.r9) as usize
}

/// The gate line (capped).
fn gate_line(what: &str, skipped: bool, rva: usize) {
    if crate::door_watch::take_line(&GATE_LINES, GATE_LINES_MAX, "boss_clear: gate lines") {
        if skipped {
            log::info!("boss_clear: the guest's helper-going-home step skipped ({what}, caller rva {rva:#x}) — in a session");
        } else {
            log::info!("boss_clear: the guest's helper-going-home step would skip (boss_clear_stays off) ({what}, caller rva {rva:#x})");
        }
    }
}

/// `BlockClear2_3`: skipped on a session guest (its context's two bits cleared as its own end step does).
fn gate_return(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook's saved registers at the function's entry (rsp = the return address, on the live stack).
    let (r, ret) = unsafe { (&*regs, (*regs).get_stack(0) as usize) };
    let ctx = r.rdx as usize;
    let (gate, would) = catch_unwind(|| gates(Handler::Return)).unwrap_or((Gate::Run, Gate::Run));
    if gate == Gate::Skip && ctx >= 0x10000 {
        // SAFETY: the event context the dispatcher passed (live for this call); the function's own last write.
        unsafe {
            let flags = (ctx + CONTEXT_FLAGS) as *mut u32;
            flags.write_volatile(flags.read_volatile() & !3);
        }
        let _ = catch_unwind(|| gate_line("BlockClear2_3", true, caller_rva(ret)));
        let obj = r.rcx as usize;
        let _ = catch_unwind(|| phantom_clear(obj, "BlockClear2_3"));
        return 0;
    }
    if would == Gate::Skip {
        let _ = catch_unwind(|| gate_line("BlockClear2_3", false, caller_rva(ret)));
    }
    call_original(r, ori)
}

/// `BlockClear_LeaveAction1` on a session guest: its departure event 0xFD3 is not sent to the other games (the context's
/// network byte cleared for this one call, then put back); its own game's copy still runs, as in build 22.
fn gate_leave_action(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook's saved registers at the function's entry (rsp = the return address, on the live stack).
    let (r, ret) = unsafe { (&*regs, (*regs).get_stack(0) as usize) };
    let ctx = r.rdx as usize;
    let (gate, would) = catch_unwind(|| gates(Handler::DepartureSend)).unwrap_or((Gate::Run, Gate::Run));
    if gate == Gate::Skip && ctx >= 0x10000 && SEND_PATH_OK.load(Ordering::Relaxed) {
        let flag = (ctx + CONTEXT_NET_FLAG) as *mut u8;
        // SAFETY: the event context the dispatcher passed (live for this call, the thunk hands it to the sender as rcx);
        // its network byte, which the sender reads once (landmarks checked at install), put back right after the call on
        // this same thread unless the call changed it.
        let before = unsafe { flag.read_volatile() };
        unsafe { flag.write_volatile(0) };
        let out = call_original(r, ori);
        unsafe {
            if flag.read_volatile() == 0 {
                flag.write_volatile(before);
            }
        }
        let _ = catch_unwind(|| {
            let what = if before != 0 {
                "BlockClear_LeaveAction1, its departure event 0xfd3 to the other games; its own game's copy ran"
            } else {
                "BlockClear_LeaveAction1: nothing was to go out (network byte 0); its own game's copy ran"
            };
            gate_line(what, true, caller_rva(ret));
        });
        let obj = r.rcx as usize;
        let _ = catch_unwind(|| phantom_clear(obj, "LeaveAction1"));
        return out;
    }
    if would == Gate::Skip {
        let _ = catch_unwind(|| {
            if gate != Gate::Skip {
                gate_line("BlockClear_LeaveAction1, its departure event 0xfd3 to the other games", false, caller_rva(ret));
            } else if crate::door_watch::take_line(&GATE_LINES, GATE_LINES_MAX, "boss_clear: gate lines") {
                log::info!(
                    "boss_clear: the guest's departure (BlockClear_LeaveAction1) ran whole: its send path differs or no context (caller rva {:#x}); the other games drop it at the read",
                    caller_rva(ret)
                );
            }
        });
    }
    call_original(r, ori)
}

/// A guest's phantom clear skip (2026-12-08, spec 01): its load and time are kept, and probe P2 names the handler's
/// object (`obj`, its rcx), that object's +0xC and the death object's owner (boss_rules), with whether they are one
/// object (static: BlockClear2 sets its object's +0xC on a phantom; the death chain stops on its owner's +0xC).
fn phantom_clear(obj: usize, what: &str) {
    if let Ok(mut c) = PHANTOM_CLEAR.try_lock() {
        *c = Some((crate::world_load::seq(), Instant::now()));
    }
    if !crate::door_watch::take_line(&OWNER_LINES, OWNER_LINES_MAX, "boss_clear: death owner lines") {
        return;
    }
    let byte = (obj >= 0x10000 && crate::door_watch::readable_always(obj + 0xC, 1)).then(|| field::<u8>(obj, 0xC));
    let owner = crate::boss_rules::death_owner().map(|(_, o)| o);
    log::info!(
        "boss_clear: block-clear object {obj:#x} byte+0xC {} ({what}); death owner {:#x} - same object {}",
        byte.map_or_else(|| "unreadable".to_string(), |b| b.to_string()),
        owner.unwrap_or(0),
        if owner == Some(obj) { "yes" } else { "no" }
    );
}

/// When this guest's last phantom clear skip came, if it was in `load` (boss_rules' P1).
pub(crate) fn phantom_clear_in(load: u32) -> Option<Instant> {
    PHANTOM_CLEAR.try_lock().ok().and_then(|c| *c).filter(|(l, _)| *l == load).map(|(_, t)| t)
}

/// Probe P5 (2026-12-08, spec 01): on the first frame of the load after a phantom clear, the death owner's stop byte
/// (whether a load rebuilds it), once per such load.
fn after_load_probe() {
    let load = crate::world_load::seq();
    let Some((clear_load, _)) = PHANTOM_CLEAR.try_lock().ok().and_then(|c| *c) else { return };
    if load <= clear_load || P5_LOAD.load(Ordering::Relaxed) == clear_load.wrapping_add(1) || crate::solo_rules::own_hp().is_none() {
        return;
    }
    P5_LOAD.store(clear_load.wrapping_add(1), Ordering::Relaxed);
    if !crate::door_watch::take_line(&OWNER_LINES, OWNER_LINES_MAX, "boss_clear: death owner lines") {
        return;
    }
    let owner = crate::boss_rules::death_owner();
    let byte = owner.and_then(|(_, o)| crate::boss_rules::stop_byte(o));
    log::info!(
        "boss_clear: after load L{load} the death owner byte reads {} (owner {:#x}; the phantom clear was in L{clear_load})",
        byte.map_or_else(|| "unreadable".to_string(), |b| b.to_string()),
        owner.map_or(0, |(_, o)| o)
    );
}

/// Whether the mod keeps this game's session as host (the host-alone rule's own test, and the boss chain's switch): the
/// host lobby, the session armed, `host_keeps_session`, `session_repeat` and `boss_clear_stays` on.
pub(crate) fn host_session_kept() -> bool {
    use crate::solo_rules::{Live, live};
    lobby() == Lobby::Host
        && crate::stay_connected::armed()
        && live(Live::HostKeepsSession)
        && live(Live::SessionRepeat)
        && crate::solo_rules::live_boss_clear_stays()
}

/// The session manager's player entries `[(entry, own mark +0xE9, arriving +0xEA)]` (empty when unreadable).
pub(crate) fn session_entries(sm: usize) -> Vec<(usize, u8, u8)> {
    let (first, end) = (field::<usize>(sm, SM_ENTRIES), field::<usize>(sm, SM_ENTRIES_END));
    if first < 0x10000 || end < first || end - first > ENTRY_SIZE * ENTRIES_MAX || !crate::door_watch::readable_always(first, end - first) {
        return Vec::new();
    }
    (first..end).step_by(ENTRY_SIZE).map(|e| (e, field::<u8>(e, ENTRY_OWN), field::<u8>(e, ENTRY_ARRIVING))).collect()
}

/// The other players' entries still arriving (+0xEA set, not this game's own entry).
fn arriving(entries: &[(usize, u8, u8)]) -> usize {
    entries.iter().filter(|(_, own, arriving)| *own == 0 && *arriving != 0).count()
}

/// The session manager's address (None: no session manager).
pub(crate) fn session_manager() -> Option<usize> {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| s as *const CSSessionManager as usize)
}

/// The session manager's "close to joiners" (every boss kill): on the host of a kept session, skipped while a player is
/// still arriving, else run and +0x18 put back (`boss_clear_joinable`; off: build 24, it runs whole).
fn gate_close_to_joiners(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook's saved registers at the function's entry.
    let r = unsafe { &*regs };
    let sm = r.rcx as usize;
    let plan = catch_unwind(|| {
        if !crate::solo_rules::live_boss_clear_joinable() || session_manager() != Some(sm) || sm < 0x10000 {
            return None;
        }
        let kept = host_session_kept();
        let entries = session_entries(sm);
        Some((kept, field::<u8>(sm, SM_CLOSED), arriving(&entries)))
    })
    .unwrap_or(None);
    let Some((kept, before, arriving)) = plan else {
        return call_original(r, ori);
    };
    if unseamless_core::session_join::skip_close(true, kept, arriving) {
        let _ = catch_unwind(|| {
            if crate::door_watch::take_line(&JOINABLE_LINES, JOINABLE_LINES_MAX, "boss_clear: joinable lines") {
                log::info!(
                    "boss_clear: the kill's close to joiners skipped ({arriving} player(s) still arriving, +0x18 {before}) — the kept session stays open"
                );
            }
        });
        return 0;
    }
    let out = call_original(r, ori);
    let _ = catch_unwind(|| {
        let after = field::<u8>(sm, SM_CLOSED);
        match unseamless_core::session_join::restore_joinable(true, kept, before, after) {
            Some(v) => {
                // SAFETY: the live session manager's byte the function just wrote (checked against the SDK's instance),
                // on the game thread that ran it.
                unsafe { ((sm + SM_CLOSED) as *mut u8).write_volatile(v) };
                if crate::door_watch::take_line(&JOINABLE_LINES, JOINABLE_LINES_MAX, "boss_clear: joinable lines") {
                    log::info!(
                        "boss_clear: the kill closed this session to joiners (+0x18 {before} -> {after}); opened again for the kept session ({arriving} entries kicked by the game)"
                    );
                }
            }
            None => {
                if crate::door_watch::take_line(&JOINABLE_LINES, JOINABLE_LINES_MAX, "boss_clear: joinable lines") {
                    log::info!(
                        "boss_clear: the kill's close to joiners ran (+0x18 {before} -> {after}, session kept {}, {arriving} entries kicked by the game)",
                        yes(kept)
                    );
                }
            }
        }
    });
    out
}

fn hook(name: &str, site: usize, prologue: &[u8], body: fn(*mut Registers, usize) -> usize) {
    if !crate::door_watch::code_matches(site, prologue) {
        log::warn!("boss_clear: {name} not hooked (the code differs at {site:#x})");
        return;
    }
    // SAFETY: a byte-checked function entry whose 14 stolen bytes hold no relative instruction; the body either calls the
    // original with every register argument or, on a session guest, does the function's own last write and returns.
    match unsafe { crate::hook::place_retn(name, site, body, CallbackOption::None, HookFlags::empty()) } {
        Ok(h) => {
            std::mem::forget(h);
            log::info!("boss_clear: {name} hooked at {site:#x}");
        }
        Err(e) => log::warn!("boss_clear: hooking {name} failed: {e:?}"),
    }
}

pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    let landmarks: [(usize, &[u8]); 4] = [
        (BOSS_LEAVE_JUMP_OFFSET, &BOSS_LEAVE_JUMP_PROLOGUE),
        (BOSS_SEND_CALL_OFFSET, &BOSS_SEND_CALL_PROLOGUE),
        (BOSS_SEND_CONTEXT_OFFSET, &BOSS_SEND_CONTEXT_PROLOGUE),
        (BOSS_SEND_NET_FLAG_OFFSET, &BOSS_SEND_NET_FLAG_PROLOGUE),
    ];
    let path_ok = landmarks.iter().all(|(offset, bytes)| crate::door_watch::code_matches(base + offset, bytes));
    SEND_PATH_OK.store(path_ok, Ordering::Relaxed);
    if !path_ok {
        log::warn!("boss_clear: the departure's send path differs; a guest's departure runs whole (build 22)");
    }
    hook("the return handler (BlockClear2_3)", base + BOSS_RETURN_OFFSET, &BOSS_RETURN_PROLOGUE, gate_return);
    hook("the leave action (BlockClear_LeaveAction1)", base + BOSS_LEAVE_ACTION_OFFSET, &BOSS_LEAVE_ACTION_PROLOGUE, gate_leave_action);
    hook("the close to joiners (0x140CB16C0)", base + CLOSE_TO_JOINERS_OFFSET, &CLOSE_TO_JOINERS_PROLOGUE, gate_close_to_joiners);
}

/// A 0x0e message read from `peer` with this family and id: true to answer it as nothing (the read hook's thread; a session
/// member's departure event, `boss_clear_stays` on). Writes the drop line, or `would drop` with the switch off.
pub(crate) fn drop_read(peer: u64, family: u32, id: u32) -> bool {
    if !DEPARTURE_IDS.contains(&(family, id)) {
        return false;
    }
    let in_session = matches!(lobby(), Lobby::Host | Lobby::Client);
    let from_member = peer != 0 && crate::steam::self_steam_id() != Some(peer);
    if !departure_drop(true, in_session, from_member, family, id, &DEPARTURE_IDS) {
        return false;
    }
    let armed = crate::solo_rules::live_boss_clear_stays();
    if crate::door_watch::take_line(&DROP_LINES, DROP_LINES_MAX, "boss_clear: drop lines") {
        let what = if armed { "dropped" } else { "would drop (boss_clear_stays off)" };
        log::info!("boss_clear: {what} a departure event from {} (family {family:#x} id {id}) — in a session", peer_tag(peer));
    }
    departure_drop(armed, in_session, from_member, family, id, &DEPARTURE_IDS)
}

/// Whether a boss was defeated on this game within `RECENT` of `now` (pure).
fn recent_at(last: Option<Instant>, now: Instant) -> bool {
    last.is_some_and(|t| now.saturating_duration_since(t) < RECENT)
}

/// Marks `defeats` seen when dropped (after this tick's record of a new defeat).
struct SeenOnDrop(u32);
impl Drop for SeenOnDrop {
    fn drop(&mut self) {
        SEEN_DEFEATS.store(self.0, Ordering::Relaxed);
    }
}
fn scopeguard_seen(defeats: u32) -> SeenOnDrop {
    SeenOnDrop(defeats)
}

/// Spec 2026-12-11/03 revised: this game's last boss defeat for the reward hold (items_both.rs). A defeat the game has
/// counted that this file's tick has not recorded yet reads as Unknown (a defeat just now: hold, never free).
pub(crate) fn last_defeat_ms() -> unseamless_core::boss_reward::LastDefeat {
    use unseamless_core::boss_reward::LastDefeat;
    let counted = crate::boss_rules::BOSS_DEFEATS.load(Ordering::Relaxed);
    let seen = SEEN_DEFEATS.load(Ordering::Relaxed);
    if seen != u32::MAX && seen != counted {
        return LastDefeat::Unknown;
    }
    match LAST_BOSS_MS.load(Ordering::Relaxed) {
        0 => LastDefeat::None,
        at => LastDefeat::At(at),
    }
}

/// A boss defeat seen in the last 30 s (any thread; false when the lock is busy).
pub(crate) fn boss_recent() -> bool {
    LAST_BOSS.try_lock().ok().is_some_and(|g| recent_at(*g, Instant::now()))
}

/// Whether a defeat opens a sampling window (pure): a change of the count after the first look, the probe on, a window
/// left this session, and not the same kill as the open window (`open_age`: how long ago it opened).
fn opens_window(before: Option<u32>, now: u32, watch_on: bool, windows: u32, open_age: Option<Duration>) -> bool {
    before.is_some_and(|b| b != now) && watch_on && windows < WINDOWS_MAX && !open_age.is_some_and(|a| a < SAME_KILL)
}

/// The confirm part of a guest's sample (pure): `pad`: the pad buttons held since the last sample (None: no pad
/// capture); `key`: a confirm key held. Returns (a confirm was seen, its text).
fn confirm_text(pad: Option<u16>, key: bool) -> (bool, String) {
    let pad_a = pad.is_some_and(|b| b & PAD_A != 0);
    let pad_text = pad.map_or("pad unknown (no input hook)".to_string(), |b| {
        format!("pad buttons {b:#06x} ({})", crate::item_popup::pad_names(b))
    });
    (pad_a || key, format!("{pad_text}, keys {}", yes(key)))
}

/// The pad buttons held now (None without the capture) and whether a confirm key is held while this game is in front
/// (a guest's window only: one foreground query and four key states a frame).
fn confirm_now() -> (Option<u16>, bool) {
    let pad = crate::input::pad_capture_on().then(|| crate::input::pad_snapshot().0);
    let key = crate::features::session_actions::this_game_in_front()
        && CONFIRM_KEYS.iter().any(|vk| {
            // SAFETY: a plain Win32 key-state query (no pointers).
            unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(*vk) as u16 & 0x8000 != 0 }
        });
    (pad, key)
}

/// The pad capture, once a process (input.rs's XInput IAT capture; with the overlay off nothing installs it, and without
/// the overlay it never blanks the pad): for a guest's samples here, and for item_popup's dialog watch on any game in a
/// session. On its own short thread, as the overlay's install does; `why` names the first asker in its line.
pub(crate) fn start_pad_capture(why: &'static str) {
    static ASKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if crate::input::pad_capture_on() || ASKED.swap(true, Ordering::Relaxed) {
        return;
    }
    let spawned = std::thread::Builder::new().name("unseamless-pad-capture".into()).spawn(move || {
        let _ = catch_unwind(move || match crate::input::install_xinput_once() {
            Ok(()) => log::info!("boss_clear: the pad capture is on for {why} (XInput import; never blanks the pad)"),
            Err(e) => log::warn!("boss_clear: no pad capture for {why} ({e}); the pad reads as unknown"),
        });
    });
    if let Err(e) = spawned {
        log::warn!("boss_clear: no pad capture for {why} (thread: {e})");
    }
}

/// Whether a confirm press seen since the last sample reached the dialog (pure): it closed after the press.
fn confirm_reached(seen: bool, before: Option<bool>, now: Option<bool>) -> &'static str {
    match (seen, before, now) {
        (false, _, _) => "-",
        (true, Some(true), Some(false)) => "yes",
        (true, _, Some(true)) => "no",
        _ => "-",
    }
}

fn yes(b: bool) -> &'static str {
    if b { "yes" } else { "no" }
}

fn game_man() -> usize {
    let base = BASE.load(Ordering::Relaxed);
    if base == 0 { 0 } else { field::<usize>(base + BOSS_GAME_MAN_OFFSET, 0) }
}

fn done_mark() -> Option<u8> {
    let pim = field::<usize>(game_man(), 0xD90);
    (pim >= 0x10000).then(|| field::<u8>(pim, 0x1A1))
}

fn age_text(steam_id: u64, kind: u8) -> String {
    match crate::net_trace::read_age(steam_id, kind) {
        Some((age, rva)) => format!("{:.2} s ago (reader rva {rva:#x})", age.as_secs_f32()),
        None => "never".to_string(),
    }
}

/// The host's sample lines: every copy here.
fn host_sample(secs: f32) {
    for c in crate::show_players::copy_views() {
        let chr = c.addr;
        let alphas = [field::<f32>(chr, 0x238), field::<f32>(chr, 0x240), field::<f32>(chr, 0x248)];
        let fade_speed = field::<f32>(chr, 0x244);
        let fade_bit = field::<u8>(chr, 0x1C7) & 0x80 != 0;
        let ctrl = field::<usize>(chr, 0x58);
        let ctrl_bit = (ctrl >= 0x10000).then(|| field::<u32>(ctrl, 0xE8) & 0x20 != 0);
        if !crate::door_watch::take_line(&SAMPLE_LINES, SAMPLE_LINES_MAX, "boss_clear: samples") {
            return;
        }
        log::info!(
            "boss_clear: {secs:.0} s after the boss flag — {}'s copy {chr:#x}: draw bit {}, alphas {:.2} {:.2} {:.2}, fade speed {fade_speed:.2}, fade bit {}, ChrCtrl+0xE8 bit 5 {}, status {} update {}, fade entry {}, 0x01 read {}, 0x18 read {}",
            peer_tag(c.steam_id),
            u8::from(!c.hidden),
            alphas[0],
            alphas[1],
            alphas[2],
            u8::from(fade_bit),
            ctrl_bit.map_or("?".to_string(), |b| u8::from(b).to_string()),
            c.load,
            c.update,
            yes(c.fading),
            age_text(c.steam_id, 0x01),
            age_text(c.steam_id, 0x18),
        );
    }
}

/// The marks LeaveAction1's local copy writes on this game's own player (PORT items 121 and 131): alpha +0x240, fade
/// speed +0x244, +0x1C7 bit 7, and ChrCtrl+0xE8 bit 5 (None: no ChrCtrl). The same reads as the host's samples of a copy.
#[derive(Clone, Copy, Debug, PartialEq)]
struct OwnFade {
    alpha: f32,
    speed: f32,
    fade_bit: bool,
    ctrl_bit: Option<bool>,
}

fn own_fade() -> Option<OwnFade> {
    let chr = crate::sdk::with_active_main_player(|p| std::ptr::from_mut(p) as usize)?;
    let ctrl = field::<usize>(chr, 0x58);
    Some(OwnFade {
        alpha: field::<f32>(chr, 0x240),
        speed: field::<f32>(chr, 0x244),
        fade_bit: field::<u8>(chr, 0x1C7) & 0x80 != 0,
        ctrl_bit: (ctrl >= 0x10000).then(|| field::<u32>(ctrl, 0xE8) & 0x20 != 0),
    })
}

/// The guest sample's own-fade part (pure).
fn own_fade_text(f: Option<OwnFade>) -> String {
    match f {
        None => "own fade unread (no active player)".to_string(),
        Some(f) => format!(
            "own alpha {:.2} fade speed {:.2} fade bit {} ChrCtrl+0xE8 bit 5 {}",
            f.alpha,
            f.speed,
            u8::from(f.fade_bit),
            f.ctrl_bit.map_or("?".to_string(), |b| u8::from(b).to_string())
        ),
    }
}

/// The guest's sample line.
fn guest_sample(secs: f32, w: &mut Watch) {
    let gm = game_man();
    let pim = field::<usize>(gm, 0xD90);
    let base = BASE.load(Ordering::Relaxed);
    let gdm = if base == 0 { 0 } else { field::<usize>(base + BOSS_GAME_DATA_MAN_OFFSET, 0) };
    // The item dialog (PORT item 131): `reached` follows it, the popup menu's top job and the item-get queue going away;
    // the yes/no dialog (travel's read, build 23's field) stays beside it.
    let view = crate::item_popup::read_with_player();
    let popup = view.map(|v| v.current() || v.job_up() || v.get_up());
    let fade = own_fade_text(own_fade());
    let item_dialog = crate::item_popup::sample_text(view);
    let (seen, confirm) = confirm_text(w.pad_seen, w.key_seen);
    w.press_seen = seen;
    let reached = confirm_reached(w.press_seen, w.last_popup, popup);
    let dialog = match crate::travel::popup_up() {
        Some(true) => "up",
        Some(false) => "down",
        None => "no popup menu",
    };
    if crate::door_watch::take_line(&SAMPLE_LINES, SAMPLE_LINES_MAX, "boss_clear: samples") {
        log::info!(
            "boss_clear: {secs:.0} s after the boss flag — PIM+0x1A1 {} +0x1A2 {}, B28 {} B29 {} B59 {}, GDM+0x8C {} +0x8D {}, {fade}, {item_dialog}, yes/no dialog {dialog}, confirm seen {} ({confirm}) reached {reached}; {}",
            field::<u8>(pim, 0x1A1),
            field::<u8>(pim, 0x1A2),
            field::<u8>(gm, 0xB28),
            field::<u8>(gm, 0xB29),
            field::<u8>(gm, 0xB59),
            field::<u8>(gdm, 0x8C),
            field::<u8>(gdm, 0x8D),
            yes(w.press_seen),
            // Spec 2026-12-11/03 revised: the item-get queue frees an entry only on an action-button press; the three
            // global action-button disables, to find what held the guest's popup after a kill in build 27 (row 0x1130's
            // own flags are not read yet).
            crate::leave_watch::disables_text(),
        );
    }
    w.press_seen = false;
    w.pad_seen = w.pad_seen.map(|_| 0);
    w.key_seen = false;
    w.last_popup = popup;
}

fn frame() {
    let lobby = lobby();
    let Ok(mut g) = WATCH.try_lock() else { return };
    let w = g.get_or_insert_with(Watch::default);
    if lobby == Lobby::None {
        w.windows = 0;
        w.open = None;
    }
    let now = Instant::now();
    let defeats = crate::boss_rules::BOSS_DEFEATS.load(Ordering::Relaxed);
    // The time is stored (below) before the count, so a reader that sees this count also sees its time.
    let _seen = scopeguard_seen(defeats);
    let before = w.defeats.replace(defeats);
    if before.is_some_and(|b| b != defeats) {
        if let Ok(mut last) = LAST_BOSS.try_lock() {
            *last = Some(now);
        }
        LAST_BOSS_MS.store(crate::net_watch::mono_ms().max(1), Ordering::Relaxed);
        let open_age = w.open.map(|(from, _)| now.saturating_duration_since(from));
        if opens_window(before, defeats, crate::solo_rules::live_boss_clear_watch(), w.windows, open_age) && lobby != Lobby::None {
            w.windows += 1;
            w.open = Some((now, now));
            w.press_seen = false;
            w.pad_seen = None;
            w.key_seen = false;
            w.last_popup = None;
            w.last_done_mark = done_mark();
            if lobby == Lobby::Client {
                start_pad_capture("the guest's confirm samples");
            }
            log::info!("boss_clear: a boss defeat (count {defeats}); sampling for {} s (window {} of {WINDOWS_MAX})", WATCH_FOR.as_secs(), w.windows);
        }
    }
    let Some((from, next)) = w.open else { return };
    if !crate::solo_rules::live_boss_clear_watch() || now.saturating_duration_since(from) > WATCH_FOR {
        w.open = None;
        return;
    }
    let secs = now.saturating_duration_since(from).as_secs_f32();
    if lobby == Lobby::Client {
        let (pad, key) = confirm_now();
        if let Some(buttons) = pad {
            w.pad_seen = Some(w.pad_seen.unwrap_or(0) | buttons);
        }
        w.key_seen |= key;
    }
    // The reward's done-mark, every frame of the window (the reward handler itself is not hooked).
    let mark = done_mark();
    if mark != w.last_done_mark {
        if crate::door_watch::take_line(&SAMPLE_LINES, SAMPLE_LINES_MAX, "boss_clear: samples") {
            let text = |m: Option<u8>| m.map_or("?".to_string(), |v| v.to_string());
            log::info!(
                "boss_clear: the reward handler ran ({secs:.1} s after the boss flag); PIM+0x1A1 {} -> {} (not put back: nothing found that reads it)",
                text(w.last_done_mark),
                text(mark)
            );
        }
        w.last_done_mark = mark;
    }
    if now < next {
        return;
    }
    w.open = Some((from, next + Duration::from_secs(1)));
    match lobby {
        Lobby::Host => host_sample(secs),
        Lobby::Client => guest_sample(secs, w),
        Lobby::None => {}
    }
}

/// Every frame on the game thread: the defeat watch and the probe's samples.
pub fn tick() {
    let _ = catch_unwind(AssertUnwindSafe(frame));
    let _ = catch_unwind(after_load_probe);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_boss_is_recent_for_30_s() {
        let t = Instant::now();
        assert!(!recent_at(None, t));
        assert!(recent_at(Some(t), t + Duration::from_secs(29)));
        assert!(!recent_at(Some(t), t + Duration::from_secs(30)));
    }

    #[test]
    fn a_window_opens_on_a_new_defeat_three_times_a_session() {
        // The first look only sets the count.
        assert!(!opens_window(None, 4, true, 0, None));
        assert!(!opens_window(Some(4), 4, true, 0, None));
        assert!(opens_window(Some(4), 5, true, 0, None));
        assert!(opens_window(Some(4), 5, true, 2, None));
        assert!(!opens_window(Some(4), 5, true, WINDOWS_MAX, None));
        assert!(!opens_window(Some(4), 5, false, 0, None));
    }

    /// Review: each game counts a kill twice (its own boss flag, then the partner's message, 58-228 ms apart live); the
    /// second count keeps the open window, so three windows cover three kills.
    #[test]
    fn the_partners_count_of_the_same_kill_keeps_the_window() {
        let ms = Duration::from_millis;
        assert!(!opens_window(Some(5), 6, true, 1, Some(ms(58))));
        assert!(!opens_window(Some(5), 6, true, 1, Some(ms(228))));
        assert!(!opens_window(Some(5), 6, true, 1, Some(SAME_KILL - ms(1))));
        assert!(opens_window(Some(5), 6, true, 1, Some(SAME_KILL)), "another kill");
        assert!(opens_window(Some(5), 6, true, 1, None), "no window open");
    }

    /// Review: the confirm is read without the overlay (pad through the capture, keys), and says when the pad is unknown.
    #[test]
    fn a_confirm_is_seen_from_the_pad_or_a_key() {
        assert_eq!(confirm_text(Some(PAD_A), false), (true, "pad buttons 0x1000 (A), keys no".to_string()));
        assert_eq!(confirm_text(Some(0x2000), false), (false, "pad buttons 0x2000 (B), keys no".to_string()), "B is not a confirm");
        assert_eq!(
            confirm_text(Some(0x8010), false),
            (false, "pad buttons 0x8010 (Y+START), keys no".to_string()),
            "Y and START are named apart from A"
        );
        assert_eq!(confirm_text(None, true), (true, "pad unknown (no input hook), keys yes".to_string()));
        assert!(!confirm_text(None, false).0);
        assert_eq!(CONFIRM_KEYS, [0x45, 0x0D, 0x20, 0x01]);
    }

    /// The guest's own fade marks (LeaveAction1's local copy): every field, an unread ChrCtrl, no player.
    #[test]
    fn the_guest_sample_names_its_own_fade_marks() {
        assert_eq!(own_fade_text(None), "own fade unread (no active player)");
        let f = OwnFade { alpha: 1.0, speed: 0.0, fade_bit: false, ctrl_bit: Some(true) };
        assert_eq!(own_fade_text(Some(f)), "own alpha 1.00 fade speed 0.00 fade bit 0 ChrCtrl+0xE8 bit 5 1");
        let f = OwnFade { alpha: 0.25, speed: 0.5, fade_bit: true, ctrl_bit: None };
        assert_eq!(own_fade_text(Some(f)), "own alpha 0.25 fade speed 0.50 fade bit 1 ChrCtrl+0xE8 bit 5 ?");
    }

    #[test]
    fn a_confirm_reached_the_dialog_only_when_it_closed() {
        assert_eq!(confirm_reached(false, Some(true), Some(false)), "-");
        assert_eq!(confirm_reached(true, Some(true), Some(false)), "yes");
        assert_eq!(confirm_reached(true, Some(true), Some(true)), "no");
        assert_eq!(confirm_reached(true, None, Some(true)), "no");
        assert_eq!(confirm_reached(true, Some(false), Some(false)), "-");
        assert_eq!(confirm_reached(true, Some(true), None), "-");
    }

    /// The two hooked entries and the globals sit where the port's research put them (rvas; the bytes are checked by
    /// scripts/port/check-source.cjs against the game).
    #[test]
    fn the_hooked_functions_are_the_chains_return_and_departure() {
        assert_eq!(BOSS_RETURN_OFFSET, 0x59_8B70);
        assert_eq!(BOSS_LEAVE_ACTION_OFFSET, 0x59_8E70);
        assert!(unseamless_core::boss_clear::BLOCK_CLEAR_FUNCTIONS.contains(&BOSS_RETURN_OFFSET));
        assert!(unseamless_core::boss_clear::BLOCK_CLEAR_FUNCTIONS.contains(&BOSS_LEAVE_ACTION_OFFSET));
        // The departure thunk loads the event id the host drops.
        assert_eq!(u32::from_le_bytes(BOSS_LEAVE_ACTION_PROLOGUE[7..11].try_into().unwrap()), unseamless_core::boss_clear::EVENT_LEAVE_ACTION);
        // The send path: the thunk's jump lands on the event sender, whose call lands on the queue-and-send function, which
        // tests the context's byte +0x73 (rdi = the context).
        let rel = |b: &[u8]| i32::from_le_bytes(b[1..5].try_into().unwrap()) as isize;
        assert_eq!((BOSS_LEAVE_JUMP_OFFSET as isize + 5 + rel(&BOSS_LEAVE_JUMP_PROLOGUE)) as usize, 0x59_2E90);
        assert_eq!((BOSS_SEND_CALL_OFFSET as isize + 5 + rel(&BOSS_SEND_CALL_PROLOGUE)) as usize, 0x59_5510);
        assert_eq!(BOSS_LEAVE_JUMP_OFFSET, BOSS_LEAVE_ACTION_OFFSET + BOSS_LEAVE_ACTION_PROLOGUE.len());
        assert_eq!(BOSS_SEND_NET_FLAG_PROLOGUE[2] as usize, CONTEXT_NET_FLAG);
        // Spec 2026-12-08 02: the kill's close to joiners.
        assert_eq!(CLOSE_TO_JOINERS_OFFSET, 0xCB_16C0);
    }

    /// Only the other players' arriving entries count (this game's own entry never).
    #[test]
    fn only_other_arriving_players_count() {
        assert_eq!(arriving(&[]), 0);
        assert_eq!(arriving(&[(1, 1, 1), (2, 0, 0)]), 0);
        assert_eq!(arriving(&[(1, 1, 0), (2, 0, 1), (3, 0, 2)]), 2);
    }
}
