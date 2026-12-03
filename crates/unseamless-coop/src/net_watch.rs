//! Fork (2026-12-02): connection and choppiness evidence (log only). Run 33: the guest's session ended
//! with code 0x81040006, which the network session raises when one of its connections is dead (static
//! analysis of 2.7.2.0: `0x1423FF640` walks the session's connections `[+0x4F0..+0x4F8)`; a connection
//! whose state `+0x68` is 0 while the session state `+0x3CC` is 2 leaves through `0x1423FF380`); and the
//! partner meter saw the host's character move on only ~14 frames a second with 2 s holds. Neither says
//! whether the packets stopped / came in bursts, or the game applied them unevenly. This module counts
//! the game's own packets per player:
//! - received: the socket worker `0x142644B70` reads each packet (`ReadP2PPacket`, channel 30), finds the
//!   connection by sender (+0x138) and hands it to `0x142647D60` -> `0x142646810(conn + 0x20, data, len)`
//!   (hooked here, register-preserving; sender = `[rcx + 0x118]`);
//! - sent: session_probe's hook on the game's send wrapper `0x142644AD0(mgr, steam id, data, len, ..)`
//!   calls [`on_send`].
//!
//! Every [`WINDOW`] in a session it logs, per player: packets and bytes in/out per second, the longest
//! gap each way, and Steam's state of the game's P2P link (`ISteamNetworking::GetP2PSessionState`:
//! active, connecting, error, relayed, bytes/packets queued; never the address). A gap over
//! [`GAP_NOTE`] is logged when the next packet arrives. Frames over [`STALL`] are logged with what the
//! game was doing. Live switch `net_watch`.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use eldenring::cs::{CSSessionManager, LobbyState};
use ilhook::x64::{CallbackOption, HookFlags, Registers, hook_closure_jmp_back};
use unseamless_core::diagnostics::peer_tag;

const WINDOW: Duration = Duration::from_secs(2);
const GAP_NOTE: Duration = Duration::from_millis(1000);
const STALL: Duration = Duration::from_millis(250);
const SLOW_FRAME: Duration = Duration::from_millis(25);

const RECV_OFFSET: usize = 0x1_4264_6810 - 0x1_4000_0000;
const RECV_PROLOGUE: [u8; 14] = [0x4C, 0x8B, 0xDC, 0x53, 0x55, 0x41, 0x56, 0x48, 0x81, 0xEC, 0xA0, 0x08, 0x00, 0x00];
/// The sender's Steam id, from the receive function's `rcx` (connection + 0x20; the id at +0x138).
const RECV_SENDER: usize = 0x118;

static BASE: AtomicUsize = AtomicUsize::new(0);

#[derive(Default, Clone, Copy)]
struct Way {
    packets: u32,
    bytes: u64,
    last: Option<Instant>,
    max_gap: Duration,
}

impl Way {
    fn note(&mut self, len: u32) -> Option<Duration> {
        let now = Instant::now();
        let gap = self.last.map(|t| now - t);
        if let Some(g) = gap {
            self.max_gap = self.max_gap.max(g);
        }
        self.last = Some(now);
        self.packets += 1;
        self.bytes += u64::from(len);
        gap
    }
}

#[derive(Default)]
struct Peer {
    inbound: Way,
    outbound: Way,
}

static PEERS: Mutex<Option<HashMap<u64, Peer>>> = Mutex::new(None);

struct Clock {
    last_frame: Option<Instant>,
    window_start: Instant,
    /// Frames of [`SLOW_FRAME`] or more in this window, and the longest frame.
    slow: u32,
    longest: Duration,
}
static CLOCK: Mutex<Option<Clock>> = Mutex::new(None);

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

fn with_peer(id: u64, f: impl FnOnce(&mut Peer)) {
    if id == 0 {
        return;
    }
    if let Ok(mut g) = PEERS.try_lock() {
        f(g.get_or_insert_with(HashMap::new).entry(id).or_default());
    }
}

pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    let site = base + RECV_OFFSET;
    if !code_reads(site, &RECV_PROLOGUE) {
        log::warn!("net_watch: the packet receive at {site:#x} does not read as expected; not hooked");
        return;
    }
    // SAFETY: a byte-checked function entry with no relative instructions in the stolen bytes; the
    // callback only reads two registers and the sender field, and counts.
    let hook = unsafe {
        hook_closure_jmp_back(
            site,
            |regs: *mut Registers| {
                let _ = catch_unwind(AssertUnwindSafe(|| {
                    // ilhook's saved registers of this call (inside the install's unsafe).
                    let (conn, len) = ((*regs).rcx as usize, (*regs).r8 as u32);
                    if !crate::solo_rules::live_net_watch() {
                        return;
                    }
                    let from = peek::<u64>(conn + RECV_SENDER);
                    let mut gap = None;
                    with_peer(from, |p| gap = p.inbound.note(len));
                    if let Some(g) = gap
                        && g >= GAP_NOTE
                    {
                        log::info!("net: no game packets from {} for {:.2} s (now one of {len} bytes)", peer_tag(from), g.as_secs_f32());
                    }
                }));
            },
            CallbackOption::None,
            HookFlags::empty(),
        )
    };
    match hook {
        Ok(h) => {
            std::mem::forget(h);
            log::info!("net_watch: game packet receive hooked at {site:#x}");
        }
        Err(e) => log::warn!("net_watch: receive hook failed: {e:?}"),
    }
}

/// From session_probe's hook on the game's send wrapper: a packet to `to`.
pub fn on_send(to: u64, len: u32) {
    if !crate::solo_rules::live_net_watch() {
        return;
    }
    let mut gap = None;
    with_peer(to, |p| gap = p.outbound.note(len));
    if let Some(g) = gap
        && g >= GAP_NOTE
    {
        log::info!("net: sent nothing to {} for {:.2} s (now {len} bytes)", peer_tag(to), g.as_secs_f32());
    }
}

/// Steam's view of the game's P2P link to `peer` (flat API `SteamAPI_ISteamNetworking_GetP2PSessionState`).
fn p2p_state(peer: u64) -> Option<String> {
    #[repr(C)]
    #[derive(Default)]
    struct P2PSessionState {
        active: u8,
        connecting: u8,
        error: u8,
        relay: u8,
        bytes_queued: i32,
        packets_queued: i32,
        _remote_ip: u32,
        _remote_port: u16,
    }
    type Accessor = unsafe extern "C" fn() -> *mut std::ffi::c_void;
    type GetState = unsafe extern "C" fn(*mut std::ffi::c_void, u64, *mut P2PSessionState) -> bool;
    use windows::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
    use windows::core::s;
    // SAFETY: plain Win32 lookups in the already-loaded steam_api64.dll; the exports have these flat-API
    // signatures (Steamworks SDK); the state struct is ours and written by Steam.
    unsafe {
        let module = GetModuleHandleA(s!("steam_api64.dll")).ok()?;
        let accessor = GetProcAddress(module, s!("SteamAPI_SteamNetworking_v006"))?;
        let get = GetProcAddress(module, s!("SteamAPI_ISteamNetworking_GetP2PSessionState"))?;
        type Proc = unsafe extern "system" fn() -> isize;
        let iface = std::mem::transmute::<Proc, Accessor>(accessor)();
        if iface.is_null() {
            return None;
        }
        let mut st = P2PSessionState::default();
        if !std::mem::transmute::<Proc, GetState>(get)(iface, peer, &mut st) {
            return Some("no P2P session".to_string());
        }
        Some(format!(
            "p2p active {} connecting {} error {} relay {} queued {} B / {} packets",
            st.active, st.connecting, st.error, st.relay, st.bytes_queued, st.packets_queued
        ))
    }
}

fn session() -> Option<(LobbyState, u32)> {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| {
        (crate::session::read(s).lobby_state, peek::<u32>(s as *const CSSessionManager as usize + 0x10))
    })
}

/// Each known player's last packet times and Steam's P2P state, right now (any thread).
pub fn log_links_now(why: &str) {
    let links: Vec<(u64, Option<Instant>, Option<Instant>)> = PEERS
        .try_lock()
        .ok()
        .and_then(|g| g.as_ref().map(|m| m.iter().map(|(id, p)| (*id, p.inbound.last, p.outbound.last)).collect()))
        .unwrap_or_default();
    let ago = |t: Option<Instant>| t.map_or("never".to_string(), |t| format!("{:.2} s ago", t.elapsed().as_secs_f32()));
    for (id, last_in, last_out) in links {
        log::info!(
            "net: {why} — {}: last packet in {}, out {} | {}",
            peer_tag(id),
            ago(last_in),
            ago(last_out),
            p2p_state(id).unwrap_or_else(|| "p2p state unavailable".to_string())
        );
    }
}

/// Every frame on the game thread.
pub fn tick() {
    let _ = catch_unwind(AssertUnwindSafe(quick_net_tick));
    let _ = catch_unwind(AssertUnwindSafe(frame));
}

/// The game's network thread period (docs/PORT-2.7.2.0.md item 73). Static analysis of 2.7.2.0: the
/// `NWMTSocketManager` thread (`DLNW3D::MTInternalThreadSteamSocketManager`, vtable `0x14327C238`) runs `while
/// (on) tick()`, `0x14263F180`: the game thread's queued sends, then `0x14263C900`: `Sleep([mgr+0x6C] * 1000 us)`
/// (`imul ecx,[rcx+6Ch],3E8h` at `0x14263C917`, re-read every tick), then every socket's receive drain
/// (`0x142644B70`, ReadP2PPacket) and the reliable layer. `[mgr+0x6C]` = 33 (`0x140CAD682`, copied in by Init):
/// both directions at ~30 Hz, so the per-frame player syncs travel and are read two at a time, and the two
/// games' slightly different periods (33.54 / 33.80 ms measured) give a ~4.3 s beat of 67 ms holes (the
/// partner's stutter on the 2026-12-02 two-PC run). Timeouts and keepalives use absolute deadlines. Each of
/// the three network singletons (global, offset): `[sub+0x10]` == 1 (initialised) -> `[sub+0x18]`
/// ManagerImplSteam -> `+0x708` SocketManagerHolder -> `+0x10` wrapper -> `+8` the thread's manager, its vtable
/// checked before the period is set to [`NET_TICK_MS`] (never 0: the sleep is skipped then and the thread
/// spins). Live switch `quick_net_tick`; off puts 33 back.
const NET_TICK_MS: u32 = 8;
const NET_TICK_VANILLA: u32 = 33;
const NET_SLEEP_CODE: usize = 0x1_4263_c917 - 0x1_4000_0000;
const NET_SLEEP_BYTES: [u8; 7] = [0x69, 0x49, 0x6C, 0xE8, 0x03, 0x00, 0x00];
const NET_THREAD_VTABLE: usize = 0x1_4327_c238 - 0x1_4000_0000;
const NET_SINGLETONS: [(usize, usize); 3] =
    [(0x1_43d8_14a8 - 0x1_4000_0000, 0x60), (0x1_43d8_06f0 - 0x1_4000_0000, 0x18), (0x1_43d8_1560 - 0x1_4000_0000, 0x48)];
static NET_TICK_FRAMES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// 0 unchecked, 1 the sleep reads as charted, 2 not.
static NET_TICK_CODE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
static NET_TICK_LOGS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn quick_net_tick() {
    // About once a second (a re-init writes the period back).
    if !NET_TICK_FRAMES.fetch_add(1, Ordering::Relaxed).is_multiple_of(60) {
        return;
    }
    let base = BASE.load(Ordering::Relaxed);
    if base == 0 {
        return;
    }
    if NET_TICK_CODE.load(Ordering::Relaxed) == 0 {
        let ok = (0..NET_SLEEP_BYTES.len()).all(|i| peek::<u8>(base + NET_SLEEP_CODE + i) == NET_SLEEP_BYTES[i]);
        NET_TICK_CODE.store(if ok { 1 } else { 2 }, Ordering::Relaxed);
        if !ok {
            log::warn!("net: the network thread's sleep does not read as expected; its period is left alone");
        }
    }
    if NET_TICK_CODE.load(Ordering::Relaxed) != 1 {
        return;
    }
    let want = if crate::solo_rules::live_quick_net_tick() { NET_TICK_MS } else { NET_TICK_VANILLA };
    for (i, (global, off)) in NET_SINGLETONS.iter().enumerate() {
        let sub = peek::<usize>(base + global);
        if sub < 0x10000 || peek::<u32>(sub + off + 0x10) != 1 {
            continue;
        }
        let imp = [0x18usize, 0x708, 0x10, 8].iter().fold(sub + off, |p, o| if p < 0x10000 { 0 } else { peek::<usize>(p + o) });
        if imp < 0x10000 || peek::<usize>(imp) != base + NET_THREAD_VTABLE {
            continue;
        }
        let now = peek::<u32>(imp + 0x6c);
        // Only the game's own value or ours is changed (anything else: leave it, log it).
        if now == want || !(now == NET_TICK_MS || now == NET_TICK_VANILLA) {
            if now != want && NET_TICK_LOGS.fetch_add(1, Ordering::Relaxed) < 10 {
                log::info!("net: network thread {i} sleeps {now} ms per tick (not changed)");
            }
            continue;
        }
        // SAFETY: an aligned u32 field of the live, vtable-checked socket-manager object; the thread reads it
        // once per tick, so a plain store is seen on its next tick.
        unsafe { ((imp + 0x6c) as *mut u32).write_volatile(want) };
        if NET_TICK_LOGS.fetch_add(1, Ordering::Relaxed) < 10 {
            log::info!("net: network thread {i} ({imp:#x}) now sleeps {want} ms per tick (was {now} ms)");
        }
    }
}

static PARAMS_LOGGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// NetworkParam's timeouts, once (one of them may be the deadline that ended run 33's session).
fn log_timeouts() {
    if PARAMS_LOGGED.load(Ordering::Relaxed) {
        return;
    }
    let line = crate::sdk::with_instance::<eldenring::cs::SoloParamRepository, _>(|repo| {
        repo.rows::<eldenring::cs::NetworkParam>().next().map(|(_, row)| {
            format!(
                "host_time_out_time {} s, guest_player_no_time_out_time {} s, host_player_no_time_out_time {} s, terminate_timeout_time {}",
                row.host_time_out_time(),
                row.guest_player_no_time_out_time(),
                row.host_player_no_time_out_time(),
                row.terminate_timeout_time()
            )
        })
    })
    .flatten();
    if let Some(line) = line {
        PARAMS_LOGGED.store(true, Ordering::Relaxed);
        log::info!("net: NetworkParam timeouts — {line}");
    }
}

fn frame() {
    if !crate::solo_rules::live_net_watch() {
        return;
    }
    log_timeouts();
    let Ok(mut clock) = CLOCK.lock() else { return };
    let c = clock.get_or_insert_with(|| Clock { last_frame: None, window_start: Instant::now(), slow: 0, longest: Duration::ZERO });
    let now = Instant::now();
    let sess = session();
    let in_session = sess.is_some_and(|(l, _)| matches!(l, LobbyState::Host | LobbyState::Client));
    let frame_time = c.last_frame.map(|last| now - last);
    if in_session && let Some(ft) = frame_time {
        // Frames of 25 ms or more (a dropped frame at 60 fps) and the longest, per window: stutter on this game.
        if ft >= SLOW_FRAME {
            c.slow += 1;
        }
        c.longest = c.longest.max(ft);
    }
    if let Some(last) = c.last_frame.replace(now)
        && now - last >= STALL
        && in_session
    {
        log::info!(
            "net: this game's frame took {:.0} ms (session {:?}, cutscene state {})",
            (now - last).as_secs_f32() * 1000.0,
            sess,
            crate::cutscene_watch::state_text()
        );
    }
    if now - c.window_start < WINDOW {
        return;
    }
    let secs = (now - c.window_start).as_secs_f32().max(0.001);
    c.window_start = now;
    let (slow, longest) = (std::mem::take(&mut c.slow), std::mem::take(&mut c.longest));
    if in_session && slow > 0 {
        log::info!(
            "net: this game had {slow} frame(s) of 25 ms or more in the last {secs:.1} s, the longest {:.0} ms",
            longest.as_secs_f32() * 1000.0
        );
    }
    let peers: Vec<(u64, Peer)> = PEERS
        .lock()
        .ok()
        .and_then(|mut g| g.as_mut().map(|m| m.iter_mut().map(|(id, p)| (*id, std::mem::take(p))).collect()))
        .unwrap_or_default();
    if !in_session {
        return;
    }
    for (id, p) in peers {
        // Keep the last-packet times across windows (only the counts and gaps reset).
        with_peer(id, |q| {
            q.inbound.last = p.inbound.last;
            q.outbound.last = p.outbound.last;
        });
        let since = |w: &Way| w.last.map_or("never".to_string(), |t| format!("{:.2} s ago", t.elapsed().as_secs_f32()));
        log::info!(
            "net: {} — in {:.1} packets/s {:.0} B/s, longest gap {:.0} ms, last {} | out {:.1} packets/s {:.0} B/s, longest gap {:.0} ms | {}",
            peer_tag(id),
            p.inbound.packets as f32 / secs,
            p.inbound.bytes as f32 / secs,
            p.inbound.max_gap.as_secs_f32() * 1000.0,
            since(&p.inbound),
            p.outbound.packets as f32 / secs,
            p.outbound.bytes as f32 / secs,
            p.outbound.max_gap.as_secs_f32() * 1000.0,
            p2p_state(id).unwrap_or_else(|| "p2p state unavailable".to_string())
        );
    }
}
