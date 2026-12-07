//! Fork (2026-12-02): every message the game's session sends or reads, by type (log only). Owner: "Let's add
//! logs to everything the networking part can run, that way we can diagnose the long load times this next
//! session." (Run 37: a guest's grace load held 15.3 s in TexStabilizeWait while the host loaded beside it.)
//!
//! Static analysis of 2.7.2.0 (read-only): the game's session messages are typed (one byte, below 0x7C) and
//! all go through CSSessionManager (`[0x143D81560]`):
//! - sending: every helper (to all `0x140CB2450`, to the members in the world `0x140CB2500`, to the host
//!   `0x140CB24CC`, ...) sends to one member with `0x140CB2130(manager, member entry, type, data, len)`;
//! - reading: every handler polls its type with `0x140CB1EE0` (any member), `0x140CB1F70` (any, with the
//!   sender) or `0x140CB2018` (one id), which all read one member's queue with
//!   `0x140CB7820(manager, member entry, type, buffer, size, in_world_only) -> length` (0 = nothing).
//!
//! Hooks (log only): the per-member send (entry) and the per-member read (wraps the call; logs only the reads
//! that returned a message). Every [`WINDOW`] in a session: per player and type, the messages and bytes each
//! way. While a load is near (this game loading, a trip starting, another game finishing a load, a session
//! change: [`detail_for`]), every message is logged with its type, length, the first bytes and the session
//! state, up to [`DETAIL_MAX`] lines a session. The side channel's frames (ours) are logged the same way.
//! Live switch `net_watch`.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use eldenring::cs::{CSSessionManager, LobbyState};
use ilhook::x64::{CallbackOption, HookFlags, Registers, hook_closure_jmp_back, hook_closure_retn};
use unseamless_core::diagnostics::peer_tag;

const WINDOW: Duration = Duration::from_secs(2);
const DETAIL_MAX: u32 = 40_000;
/// Message types never traced one by one (per-frame player sync 0x01, 0x02 bursts, 0x04, 0x1a, 0x24, 0x31).
const NOISY: [u8; 6] = [0x01, 0x02, 0x04, 0x1a, 0x24, 0x31];

const SEND_OFFSET: usize = 0x1_40cb_2130 - 0x1_4000_0000;
const SEND_PROLOGUE: [u8; 19] = [
    0x48, 0x8B, 0xC4, 0x57, 0x41, 0x54, 0x41, 0x55, 0x41, 0x56, 0x41, 0x57, 0x48, 0x81, 0xEC, 0x80, 0x00, 0x00, 0x00,
];
const READ_OFFSET: usize = 0x1_40cb_7820 - 0x1_4000_0000;
const READ_PROLOGUE: [u8; 17] = [0x48, 0x89, 0x6C, 0x24, 0x10, 0x48, 0x89, 0x74, 0x24, 0x18, 0x48, 0x89, 0x7C, 0x24, 0x20, 0x41, 0x56];
/// A member entry's Steam id (CSSessionManager's member list, 0x100 per entry).
const MEMBER_STEAM_ID: usize = 0x10;

/// The types this fork's notes have named (the rest are logged by number).
fn type_name(t: u8) -> &'static str {
    match t {
        0x03 => "block owner",
        0x07 => "character id",
        0x08 => "base data",
        0x0B => "chr type",
        0x11 => "remote grace list",
        0x12 => "mount",
        0x16 => "wanted characters",
        0x35 => "block claim",
        0x36 => "world info",
        0x43 => "block state",
        0x53 => "world time",
        0x60 => "in-area warp",
        0x65 => "warping",
        0x68 => "cutscene",
        _ => "",
    }
}

static BASE: AtomicUsize = AtomicUsize::new(0);
static DETAIL_LINES: AtomicU32 = AtomicU32::new(0);

/// The game's cutscene end message.
const CUTSCENE_END: u8 = 0x66;
/// When this game last read a cutscene end (0x66). In a session only the host sends it (build 20, both logs: the host
/// sent 0x66 at its scene's end, the guest never sent one), so on a guest it is the host's scene ending. Recorded
/// whatever the switch `net_watch` says; cutscene_watch's end wait reads it (docs/plans/2026-12-05b/
/// 01-cutscene-end-black-screen.md). A game without the read hook has no time here and R1 falls back to its 3 s arm.
static LAST_HOST_END: Mutex<Option<Instant>> = Mutex::new(None);

/// When this game last read a cutscene end (0x66) from another game, if it did.
pub(crate) fn last_host_end() -> Option<Instant> {
    LAST_HOST_END.try_lock().ok().and_then(|g| *g)
}

/// Whether a message read by the per-member read is the cutscene end (pure).
fn is_cutscene_end(len: u32, kind: u32) -> bool {
    len != 0 && (kind & 0xff) as u8 == CUTSCENE_END
}

/// The game's cutscene start message (the host's send `0x140CA39A0`).
const CUTSCENE_START: u8 = 0x68;

/// Whether a message read by the per-member read is a cutscene start (pure).
fn is_cutscene_start(len: u32, kind: u32) -> bool {
    len != 0 && (kind & 0xff) as u8 == CUTSCENE_START
}

/// The game's wanted-characters list (another game asks for the characters this game owns; answered by 0x17).
const WANTED_LIST: u8 = 0x16;

/// Whether a message read by the per-member read is a wanted-characters list (pure).
fn is_wanted_list(len: u32, kind: u32) -> bool {
    len != 0 && (kind & 0xff) as u8 == WANTED_LIST
}

struct Detail {
    until: Instant,
    since: Instant,
}
static DETAIL: Mutex<Option<Detail>> = Mutex::new(None);

/// (peer, inbound, type) -> (messages, bytes) this window.
type Counts = HashMap<(u64, bool, u16), (u32, u64)>;
/// (type, messages, bytes).
type TypeCount = (u16, u32, u64);
static COUNTS: Mutex<Option<Counts>> = Mutex::new(None);
static WINDOW_START: Mutex<Option<Instant>> = Mutex::new(None);
static LAST_LOBBY: Mutex<Option<String>> = Mutex::new(None);

/// The side channel's frames share the counts with type numbers above 0xFF (0x100 + the frame's tag).
const SIDE_BASE: u16 = 0x100;

fn peek<T: Copy + Default>(addr: usize) -> T {
    if addr < 0x10000 {
        return T::default();
    }
    // SAFETY: callers pass fields of live game objects.
    unsafe { (addr as *const T).read_volatile() }
}

fn code_reads(site: usize, expected: &[u8]) -> bool {
    (0..expected.len()).all(|i| peek::<u8>(site + i) == expected[i])
}

/// Log every message for the next `secs` seconds (extends an open window; says so when it opens).
pub fn detail_for(secs: u64, why: &str) {
    let now = Instant::now();
    let Ok(mut g) = DETAIL.lock() else { return };
    match g.as_mut() {
        Some(d) if d.until > now => d.until = d.until.max(now + Duration::from_secs(secs)),
        _ => {
            if DETAIL_LINES.load(Ordering::Relaxed) < DETAIL_MAX {
                log::info!("net: every message logged for {secs} s ({why})");
            }
            *g = Some(Detail { until: now + Duration::from_secs(secs), since: now });
        }
    }
}

/// Milliseconds since the open detail window began, if one is open and lines are left.
fn detail_ms() -> Option<f32> {
    let g = DETAIL.try_lock().ok()?;
    let d = g.as_ref()?;
    let now = Instant::now();
    if now >= d.until || DETAIL_LINES.fetch_add(1, Ordering::Relaxed) >= DETAIL_MAX {
        return None;
    }
    Some((now - d.since).as_secs_f32() * 1000.0)
}

fn count(peer: u64, inbound: bool, kind: u16, len: u32) {
    if let Ok(mut g) = COUNTS.try_lock() {
        let e = g.get_or_insert_with(HashMap::new).entry((peer, inbound, kind)).or_default();
        e.0 += 1;
        e.1 += u64::from(len);
    }
}

fn session_text() -> String {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| {
        format!("lobby {:?} protocol {}", crate::session::read(s).lobby_state, peek::<u32>(s as *const CSSessionManager as usize + 0x10))
    })
    .unwrap_or_else(|| "no session manager".to_string())
}

/// The first 8 bytes of a message as hex, with a Steam ID in them masked (`scrub::hex_head`: type 0x36
/// starts with one). Up to 7 bytes more of the same message are read, so an id that starts inside the shown
/// 8 bytes is seen whole; never past the message's own length and never past `readable`, the bytes the
/// caller's buffer is known to hold ([`head_len`]).
fn head(data: usize, len: u32, readable: u32) -> String {
    let bytes: Vec<u8> = (0..head_len(len, readable)).map(|i| peek::<u8>(data + i)).collect();
    unseamless_core::scrub::hex_head(&bytes, HEAD_SHOWN)
}

/// How many bytes [`head`] reads of a message of `len` bytes lying in memory of which `readable` bytes are
/// known to be the caller's: the shown bytes and the look-ahead, bounded by both. A read handler's buffer
/// can be smaller than the look-ahead, and nothing here shows that the game's read never answers with more
/// than the buffer holds, so the buffer's size bounds the read as well.
fn head_len(len: u32, readable: u32) -> usize {
    (len.min(readable) as usize).min(HEAD_SHOWN + 7)
}

/// How many bytes of a message a trace line shows.
const HEAD_SHOWN: usize = 8;

/// One message to or from a member. `len` is the message's length (counted and printed); `readable` is how
/// many bytes at `data` may be read for the line's head (a send: the same; a read: no more than the
/// handler's buffer).
fn on_message(inbound: bool, member: usize, kind: u32, data: usize, len: u32, readable: u32) {
    if !crate::solo_rules::live_net_watch() {
        return;
    }
    let peer = peek::<u64>(member + MEMBER_STEAM_ID);
    let kind = (kind & 0xff) as u8;
    count(peer, inbound, u16::from(kind), len);
    // The types sent every frame or in bursts of hundreds are counted, never traced line by line: on the
    // 2026-12-02 two-PC run their lines (~70 a frame, ~90 us each on the game thread) made the host's frames
    // 21-22 ms during every burst of the guest's 0x02.
    if NOISY.contains(&kind) {
        return;
    }
    if let Some(ms) = detail_ms() {
        log::info!(
            "net: +{ms:.0} ms {} {kind:#04x} {} {len} B {} {} [{}] ({})",
            if inbound { "read" } else { "sent" },
            type_name(kind),
            if inbound { "from" } else { "to" },
            peer_tag(peer),
            head(data, len, readable),
            session_text()
        );
    }
}

/// From steam.rs: one of our side-channel frames to / from `peer`.
pub fn on_side_frame(inbound: bool, peer: u64, bytes: &[u8]) {
    if !crate::solo_rules::live_net_watch() {
        return;
    }
    let tag = bytes.first().copied().unwrap_or(0);
    count(peer, inbound, SIDE_BASE + u16::from(tag), bytes.len() as u32);
    if let Some(ms) = detail_ms() {
        // Never the whole frame: the helper looks at everything it is given.
        let head = unseamless_core::scrub::hex_head(&bytes[..bytes.len().min(HEAD_SHOWN + 7)], HEAD_SHOWN);
        log::info!(
            "net: +{ms:.0} ms side channel {} tag {tag:#04x} {} B {} {} [{}]",
            if inbound { "read" } else { "sent" },
            bytes.len(),
            if inbound { "from" } else { "to" },
            peer_tag(peer),
            head
        );
    }
}

/// The per-member read's trampoline: manager, member, type, buffer, then on the stack the size and the in-world flag.
type ReadFn = extern "win64" fn(usize, usize, u32, usize, u32, u8) -> u32;
/// The arguments [`gate_read`] forwards, for its row of `hook::RETN_ARITY` (PORT item 107).
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const READ_FORWARDS: usize = <ReadFn as crate::hook::Arity>::ARGS;

/// The per-member read, wrapped: forwards every argument (two on the stack) and logs a message it returned.
fn gate_read(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook's saved registers at the function's entry: rcx manager, rdx member, r8d type, r9 buffer,
    // [rsp+0x28] size, [rsp+0x30] in-world flag (rsp = the return address).
    let (mgr, member, kind, buf, size, flag) = unsafe {
        let r = &*regs;
        (r.rcx as usize, r.rdx as usize, r.r8 as u32, r.r9 as usize, r.get_stack(5) as u32, r.get_stack(6) as u8)
    };
    // SAFETY: the byte-checked original, called with its own arguments.
    let len = unsafe { std::mem::transmute::<usize, ReadFn>(ori)(mgr, member, kind, buf, size, flag) };
    if is_cutscene_end(len, kind)
        && let Ok(mut g) = LAST_HOST_END.try_lock()
    {
        *g = Some(Instant::now());
    }
    // A cutscene start read by this game (the guest): its message and the guest's wait slot (live switch
    // `melina_watch`, cutscene_watch.rs; docs/plans/2026-12-05b/05-melina-torrent-probes.md).
    if is_cutscene_start(len, kind) {
        let _ = catch_unwind(AssertUnwindSafe(|| crate::cutscene_watch::on_cutscene_read(buf, len.min(size))));
    }
    // A wanted-characters list read by this game: its own reply is made due on the game thread's next join_speed tick
    // (live switch `quick_wanted_reply`; docs/plans/2026-12-06/10-torrent-ready-sooner.md). A flag and a time are set; no
    // byte of the message is read (the member is passed as a key for the sender's cadence, never read). Outside the
    // `net_watch` gate, like the cutscene messages.
    if is_wanted_list(len, kind) {
        let _ = catch_unwind(|| crate::join_speed::wanted_list_read(member));
    }
    if len != 0 {
        // The head is read from the handler's buffer: no further than that buffer goes.
        let _ = catch_unwind(AssertUnwindSafe(|| on_message(true, member, kind, buf, len, len.min(size))));
    }
    len as usize
}

pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    let send = base + SEND_OFFSET;
    if code_reads(send, &SEND_PROLOGUE) {
        // SAFETY: a byte-checked function entry with no relative instruction in the stolen bytes; the
        // callback reads the arguments and logs (registers untouched).
        let hook = unsafe {
            hook_closure_jmp_back(
                send,
                |regs: *mut Registers| {
                    let r = &*regs;
                    let (member, kind, data, len) = (r.rdx as usize, r.r8 as u32, r.r9 as usize, r.get_stack(5) as u32);
                    // A send's length is the caller's own data length.
                    let _ = catch_unwind(AssertUnwindSafe(|| on_message(false, member, kind, data, len, len)));
                },
                CallbackOption::None,
                HookFlags::empty(),
            )
        };
        match hook {
            Ok(h) => {
                std::mem::forget(h);
                log::info!("net_trace: the session's per-member send hooked at {send:#x}");
            }
            Err(e) => log::warn!("net_trace: send hook failed: {e:?}"),
        }
    } else {
        log::warn!("net_trace: the per-member send at {send:#x} does not read as expected; not hooked");
    }
    let read = base + READ_OFFSET;
    if !code_reads(read, &READ_PROLOGUE) {
        log::warn!("net_trace: the per-member read at {read:#x} does not read as expected; not hooked");
        return;
    }
    // SAFETY: a byte-checked function entry with no relative instruction in the stolen bytes; the body
    // forwards every argument to the original.
    match unsafe { hook_closure_retn(read, gate_read, CallbackOption::None, HookFlags::empty()) } {
        Ok(h) => {
            std::mem::forget(h);
            log::info!("net_trace: the session's per-member read hooked at {read:#x}");
        }
        Err(e) => log::warn!("net_trace: read hook failed: {e:?}"),
    }
}

/// Every frame on the game thread: the per-type summary, and a detail window at each session change.
pub fn tick() {
    let _ = catch_unwind(AssertUnwindSafe(frame));
}

fn frame() {
    if !crate::solo_rules::live_net_watch() {
        return;
    }
    let lobby = crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state);
    let text = format!("{lobby:?}");
    let changed = LAST_LOBBY.lock().map(|mut g| g.replace(text.clone()).as_ref() != Some(&text)).unwrap_or(false);
    if changed {
        detail_for(30, &format!("the session is now {text}"));
    }
    let now = Instant::now();
    let Ok(mut start) = WINDOW_START.lock() else { return };
    let began = *start.get_or_insert(now);
    if now - began < WINDOW {
        return;
    }
    *start = Some(now);
    let counts = COUNTS.lock().ok().and_then(|mut g| g.take()).unwrap_or_default();
    if !matches!(lobby, Some(LobbyState::Host | LobbyState::Client)) || counts.is_empty() {
        return;
    }
    let mut by_peer: HashMap<(u64, bool), Vec<TypeCount>> = HashMap::new();
    for ((peer, inbound, kind), (n, bytes)) in counts {
        by_peer.entry((peer, inbound)).or_default().push((kind, n, bytes));
    }
    // Spec 2026-12-05b/06 item 7: the game's sends to this game's own member slot are not a peer's traffic.
    let own = crate::steam::self_steam_id();
    let mut keys: Vec<(u64, bool)> = by_peer.keys().copied().filter(|(peer, _)| listed_peer(*peer, own)).collect();
    keys.sort();
    for key in keys {
        let mut list = by_peer.remove(&key).unwrap_or_default();
        list.sort();
        let text: Vec<String> = list
            .iter()
            .map(|(k, n, b)| if *k >= SIDE_BASE { format!("side {:#04x} x{n} {b} B", k - SIDE_BASE) } else { format!("{k:#04x} x{n} {b} B") })
            .collect();
        log::info!(
            "net: messages {} {} over {:.1} s — {}",
            if key.1 { "read from" } else { "sent to" },
            peer_tag(key.0),
            (now - began).as_secs_f32(),
            text.join(", ")
        );
    }
}

/// Whether a member's counts get a line in the per-peer summary (pure): not this game's own slot.
fn listed_peer(peer: u64, own: Option<u64>) -> bool {
    own != Some(peer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_games_own_slot_is_left_out_of_the_summary() {
        assert!(!listed_peer(7, Some(7)));
        assert!(listed_peer(8, Some(7)));
        assert!(listed_peer(7, None), "own id not known yet: listed as before");
    }

    #[test]
    fn only_a_read_cutscene_end_counts_as_the_hosts_end() {
        assert!(is_cutscene_end(4, 0x66));
        assert!(is_cutscene_end(4, 0x1_0066), "the type is the low byte");
        assert!(!is_cutscene_end(0, 0x66), "nothing read");
        assert!(!is_cutscene_end(4, 0x68), "the cutscene start");
        assert!(!is_cutscene_end(4, 0x39), "the skip");
        assert!(is_cutscene_start(16, 0x68));
        assert!(is_cutscene_start(16, 0x1_0068), "the type is the low byte");
        assert!(!is_cutscene_start(0, 0x68), "nothing read");
        assert!(!is_cutscene_start(4, 0x66), "the end");
    }

    #[test]
    fn a_wanted_list_read_is_recognised() {
        assert!(is_wanted_list(204, 0x16));
        assert!(is_wanted_list(8, 0x1_0016), "the type is the low byte");
        assert!(!is_wanted_list(0, 0x16), "nothing read");
        assert!(!is_wanted_list(150, 0x17), "the reply itself");
        assert!(!is_wanted_list(4, 0x03), "the block owner");
        assert!(!is_wanted_list(4, 0x66) && !is_wanted_list(16, 0x68), "the cutscene messages");
    }

    #[test]
    fn the_head_is_read_no_further_than_the_message_and_the_buffer() {
        // A send (the caller's own length): the shown bytes and up to 7 more.
        assert_eq!(head_len(0, 0), 0);
        assert_eq!(head_len(5, 5), 5);
        assert_eq!(head_len(15, 15), 15);
        assert_eq!(head_len(4096, 4096), HEAD_SHOWN + 7);
        // A read into a buffer smaller than the answered length: the buffer bounds it.
        assert_eq!(head_len(40, 8), 8);
        assert_eq!(head_len(40, 12), 12);
        assert_eq!(head_len(40, 0), 0);
        // A buffer larger than the message: the message bounds it.
        assert_eq!(head_len(3, 256), 3);
        assert_eq!(head_len(u32::MAX, u32::MAX), HEAD_SHOWN + 7);
    }
}
