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
//!
//! 2026-12-07 (docs/plans/2026-12-07b/02-boss-clear-keeps-session.md, PORT item 121), whatever the switches:
//! - every read that returned a message notes its time, its caller (rva) and its rate per member and type
//!   ([`read_age`], [`read_notes`]: net_watch's unread guard and boss_clear's samples);
//! - type 0x0e (a Lua event: family, id, two arguments) in and out gets its own line, the first 20 per id, then a
//!   count per id each window (with `boss_clear_watch` or `net_watch` on);
//! - a session member's departure event (boss_clear::drop_read) is answered as nothing: the game's read has taken it
//!   off the queue, so no handler runs it and its chunk is free.
//!
//! 2026-12-07 (docs/plans/2026-12-07/01-combat-probes.md, PORT item 137, live switch `combat_watch`, log only): in combat
//! every message of a combat type gets its own line ([`combat_message`], outside the `net_watch` gate); each send's
//! type goes to the hit open on its thread (combat_watch::on_send); each 0x04 read is walked for the watched enemies'
//! records (combat_watch::on_sync_read).

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use eldenring::cs::{CSSessionManager, LobbyState};
use ilhook::x64::{CallbackOption, HookFlags, Registers};
use unseamless_core::diagnostics::peer_tag;

const WINDOW: Duration = Duration::from_secs(2);
const DETAIL_MAX: u32 = 40_000;
/// docs/plans/2026-12-07c/11-logs-that-last-and-fewer-hitches.md decision 1 (live switch `log_budgets`): the host used
/// 39,701 of build 23's [`DETAIL_MAX`] in 46 minutes (one more trip and the trace would have stopped for the session).
/// With the switch each trace window has its own [`WINDOW_LINES_MAX`] lines and the session total is a safety cap.
/// docs/plans/2026-12-08/14-smaller-logs-and-missing-probes.md decision 1 (same switch): 1000 a window (build 24: 3000),
/// [`TRACE_TYPE_LINES`] per message type in a window, the side channel's tag 0x55 counted, and fewer windows
/// ([`opens_window`]).
const DETAIL_SAFETY_MAX: u32 = 60_000;
const WINDOW_LINES_MAX: u32 = unseamless_core::log_budget::TRACE_WINDOW_LINES;
use unseamless_core::log_budget::{SIDE_COUNTED_TAG, TRACE_TYPE_LINES};
/// The game's unnamed 8-byte message 0x26 (3 a frame per member during loads and deaths: 1.19 MB of the host's trace):
/// with `log_budgets` counted per window and member, never traced one by one.
const COUNTED_PER_WINDOW: u8 = 0x26;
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
    /// The window's number in this process, its own counts (`log_budgets`) and whether its summary was written.
    n: u32,
    trace: TraceWindow,
    summarized: bool,
}
static DETAIL: Mutex<Option<Detail>> = Mutex::new(None);
/// Trace windows opened so far.
static WINDOWS: AtomicU32 = AtomicU32::new(0);

/// The session cap of the trace lines: build 23's, or the safety cap with `log_budgets`.
fn detail_max() -> u32 {
    if crate::solo_rules::live_log_budgets() { DETAIL_SAFETY_MAX } else { DETAIL_MAX }
}

/// What a trace line does in its window (pure, [`TraceWindow::admit`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TraceAdmit {
    Write,
    /// The window's first line over [`WINDOW_LINES_MAX`]: its one cap line instead.
    Cap,
    /// Spec 2026-12-08/14: the window's first line of a type past [`TRACE_TYPE_LINES`]: the window's one type-cap line.
    TypeCap,
    Skip,
}

/// Why a message is counted instead of traced with `log_budgets` (pure, [`untraced`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Untraced {
    /// Addressed to (or read from) this game's own Steam id: the game's send loop includes the local member (one Steam
    /// P2P session throughout, so probably no network traffic): 1.45 MB of the host's trace.
    Own,
    /// Message [`COUNTED_PER_WINDOW`].
    PerWindow,
}

/// Whether a message is counted, not traced (pure): only with `log_budgets`.
fn untraced(budgets: bool, peer: u64, own: Option<u64>, kind: u8) -> Option<Untraced> {
    if !budgets {
        return None;
    }
    if own == Some(peer) {
        Some(Untraced::Own)
    } else if kind == COUNTED_PER_WINDOW {
        Some(Untraced::PerWindow)
    } else {
        None
    }
}

/// One trace window's own counts (pure): its lines against [`WINDOW_LINES_MAX`], the lines over it, the messages to
/// this game itself and message 0x26 per member.
#[derive(Default)]
struct TraceWindow {
    lines: u32,
    over: u32,
    cap_said: bool,
    own: u32,
    own_bytes: u64,
    per_member: std::collections::BTreeMap<u64, (u32, u64)>,
    /// Spec 2026-12-08/14: lines per message type (side-channel tags at 0x100 + tag), the types' lines past
    /// [`TRACE_TYPE_LINES`], whether the type-cap line was written, and the side channel's tag 0x55 frames counted.
    per_type: std::collections::BTreeMap<u16, u32>,
    type_over: std::collections::BTreeMap<u16, u32>,
    type_cap_said: bool,
    side: u32,
    side_bytes: u64,
}

impl TraceWindow {
    /// Spec 2026-12-08/14 (`log_budgets`): a line of type `kind` (pure): past [`TRACE_TYPE_LINES`] of its type it is
    /// counted (the window's one type-cap line first), else the window's own budget ([`TraceWindow::admit`]).
    fn admit_kind(&mut self, kind: u16) -> TraceAdmit {
        let n = self.per_type.get(&kind).copied().unwrap_or(0);
        if n >= TRACE_TYPE_LINES {
            *self.type_over.entry(kind).or_default() += 1;
            if self.type_cap_said {
                return TraceAdmit::Skip;
            }
            self.type_cap_said = true;
            return TraceAdmit::TypeCap;
        }
        let step = self.admit();
        if step == TraceAdmit::Write {
            // A window's types are few (one byte each); bounded anyway.
            if self.per_type.len() < 512 || self.per_type.contains_key(&kind) {
                self.per_type.insert(kind, n + 1);
            }
        }
        step
    }

    /// Whether a line of type `kind` is still under its type's lines (pure).
    fn type_open(&self, kind: u16) -> bool {
        self.per_type.get(&kind).copied().unwrap_or(0) < TRACE_TYPE_LINES
    }

    /// A side-channel frame counted, not traced (spec 2026-12-08/14).
    fn count_side(&mut self, len: u32) {
        self.side += 1;
        self.side_bytes += u64::from(len);
    }

    fn admit(&mut self) -> TraceAdmit {
        if self.lines < WINDOW_LINES_MAX {
            self.lines += 1;
            return TraceAdmit::Write;
        }
        self.over += 1;
        if self.cap_said {
            return TraceAdmit::Skip;
        }
        self.cap_said = true;
        TraceAdmit::Cap
    }

    fn count(&mut self, why: Untraced, peer: u64, len: u32) {
        match why {
            Untraced::Own => {
                self.own += 1;
                self.own_bytes += u64::from(len);
            }
            Untraced::PerWindow => {
                // A window's members are few; past 16 a new one is not counted apart.
                if self.per_member.len() < 16 || self.per_member.contains_key(&peer) {
                    let e = self.per_member.entry(peer).or_default();
                    e.0 += 1;
                    e.1 += u64::from(len);
                }
            }
        }
    }

    /// The window's summary line (pure; `tag` names a member): None when nothing was counted or cut.
    fn summary(&self, n: u32, tag: impl Fn(u64) -> String) -> Option<String> {
        if self.own == 0 && self.per_member.is_empty() && self.over == 0 && self.side == 0 && self.type_over.is_empty() {
            return None;
        }
        let members: Vec<String> = self.per_member.iter().map(|(p, (c, b))| format!("{} x{c} {b} B", tag(*p))).collect();
        let (count, bytes) = self.per_member.values().fold((0u32, 0u64), |a, v| (a.0 + v.0, a.1 + v.1));
        let mut line = format!(
            "net_trace: window {n}: {} messages to this game itself (not traced, {} B); 0x26 x{count} ({bytes} bytes) per member [{}]; {} lines over the window's {WINDOW_LINES_MAX}",
            self.own,
            self.own_bytes,
            members.join(", "),
            self.over
        );
        // Spec 2026-12-08/14: what the window counted instead of tracing.
        if self.side > 0 {
            line.push_str(&format!("; side channel tag {SIDE_COUNTED_TAG:#04x} x{} ({} B) counted", self.side, self.side_bytes));
        }
        if !self.type_over.is_empty() {
            let types: Vec<String> = self.type_over.iter().map(|(k, c)| format!("{} x{c}", kind_text(*k))).collect();
            line.push_str(&format!("; past {TRACE_TYPE_LINES} lines of their type [{}]", types.join(", ")));
        }
        Some(line)
    }
}

/// A traced type's name in a summary (pure): `0x36`, or `side 0x55` for a side-channel tag.
fn kind_text(kind: u16) -> String {
    if kind >= SIDE_BASE { format!("side {:#04x}", kind - SIDE_BASE) } else { format!("{kind:#04x}") }
}

/// Spec 2026-12-08/14 decision 1 ("fewer triggers", `log_budgets`): whether a trace window opens (or is extended) for
/// `why` (pure). Build 24's host opened 18 windows; the ones for another game's finished load (that game's own log
/// traces its load) and for this game leaving a session or having none (nothing of a session left to trace) no longer
/// open. This game's own load, a trip (either player's: spec 02's travel drops) and a session being made or joined do.
fn opens_window(budgets: bool, why: &str) -> bool {
    if !budgets {
        return true;
    }
    !(why == "another game finished loading"
        || why == "the session is now None"
        || why == "the session is now Some(None)"
        || why == "the session is now Some(OnLeaveSession)")
}

/// Whether the one "windows not opened" line was written (spec 2026-12-08/14).
static WINDOW_SKIP_SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Writes a finished window's summary once (`log_budgets`).
fn write_summary(d: &mut Detail) {
    if d.summarized {
        return;
    }
    d.summarized = true;
    if let Some(line) = d.trace.summary(d.n, peer_tag) {
        log::info!("{line}");
    }
}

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
    // The game's bytes, read through every hook and patch this mod placed (spec 07, PORT item 149).
    crate::patch::code_matches(site, expected)
}

/// Log every message for the next `secs` seconds (extends an open window; says so when it opens).
pub fn detail_for(secs: u64, why: &str) {
    if !opens_window(crate::solo_rules::live_log_budgets(), why) {
        if !WINDOW_SKIP_SAID.swap(true, Ordering::Relaxed) {
            log::info!(
                "log_budgets: trace windows for another game's finished load and for leaving a session are not opened (first: {why})"
            );
        }
        return;
    }
    let now = Instant::now();
    let Ok(mut g) = DETAIL.lock() else { return };
    match g.as_mut() {
        Some(d) if d.until > now => d.until = d.until.max(now + Duration::from_secs(secs)),
        _ => {
            // Spec 2026-12-07c/11: the window that ended gets its summary before the next one opens.
            if let Some(old) = g.as_mut() {
                write_summary(old);
            }
            let n = WINDOWS.fetch_add(1, Ordering::Relaxed) + 1;
            if DETAIL_LINES.load(Ordering::Relaxed) < detail_max() {
                if crate::solo_rules::live_log_budgets() {
                    log::info!("net: every message logged for {secs} s ({why}) — trace window {n}");
                } else {
                    log::info!("net: every message logged for {secs} s ({why})");
                }
            }
            *g = Some(Detail { until: now + Duration::from_secs(secs), since: now, n, trace: TraceWindow::default(), summarized: false });
        }
    }
}

/// Every frame (`log_budgets`): a window that ended gets its summary line.
fn close_window() {
    let Ok(mut g) = DETAIL.try_lock() else { return };
    if let Some(d) = g.as_mut()
        && Instant::now() >= d.until
    {
        write_summary(d);
    }
}

/// Milliseconds since the open detail window began, if one is open and lines are left for a message of type `kind`
/// (side-channel tags at [`SIDE_BASE`] + tag).
fn detail_ms(kind: u16) -> Option<f32> {
    let mut g = DETAIL.try_lock().ok()?;
    let d = g.as_mut()?;
    let now = Instant::now();
    if now >= d.until {
        return None;
    }
    // Spec 2026-12-07c/11 (`log_budgets`): the window's own budget, one cap line.
    if crate::solo_rules::live_log_budgets() {
        match d.trace.admit_kind(kind) {
            TraceAdmit::Write => {}
            TraceAdmit::Cap => {
                log::info!(
                    "{} (window {}); the rest of this window is counted, not traced",
                    unseamless_core::log_budget::cap_line("trace lines", WINDOW_LINES_MAX, unseamless_core::log_budget::Per::Window),
                    d.n
                );
                return None;
            }
            TraceAdmit::TypeCap => {
                log::info!(
                    "{} (window {}, first {}); counted in the window's summary",
                    unseamless_core::log_budget::cap_line(
                        "trace lines of one message type",
                        TRACE_TYPE_LINES,
                        unseamless_core::log_budget::Per::Window
                    ),
                    d.n,
                    kind_text(kind)
                );
                return None;
            }
            TraceAdmit::Skip => return None,
        }
    }
    if DETAIL_LINES.fetch_add(1, Ordering::Relaxed) >= detail_max() {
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
/// How many bytes of a combat message its line shows (spec 2026-12-07/01 P3).
const COMBAT_HEAD_SHOWN: usize = 16;
/// The enemies' position message (per frame, one record per character; walked for combat_watch).
const SYNC_RECORDS: u8 = 0x04;

/// How many bytes [`combat_head`] reads (pure): the shown 16 and the look-ahead, bounded by the message and the buffer.
fn combat_head_len(len: u32, readable: u32) -> usize {
    (len.min(readable) as usize).min(COMBAT_HEAD_SHOWN + 7)
}

/// The first 16 bytes of a combat message as hex (a Steam ID in them masked, as [`head`]).
fn combat_head(data: usize, len: u32, readable: u32) -> String {
    let bytes: Vec<u8> = (0..combat_head_len(len, readable)).map(|i| peek::<u8>(data + i)).collect();
    unseamless_core::scrub::hex_head(&bytes, COMBAT_HEAD_SHOWN)
}

/// Whether the load detail window is open with lines left (it then logs every message itself); nothing consumed.
/// Cross review of build 24: the same limits as [`detail_ms`] (the session cap [`detail_max`], and with `log_budgets`
/// the window's own [`WINDOW_LINES_MAX`]), so a combat message is never traced and combat-lined twice, nor neither.
/// Spec 2026-12-08/14: with `log_budgets` also its type's own lines ([`TraceWindow::type_open`]).
fn detail_open(kind: u16) -> bool {
    let window =
        DETAIL.try_lock().ok().and_then(|g| g.as_ref().map(|d| (Instant::now() < d.until, d.trace.lines, d.trace.type_open(kind))));
    let Some((open, window_lines, type_open)) = window else { return false };
    let budgets = crate::solo_rules::live_log_budgets();
    trace_takes(open, DETAIL_LINES.load(Ordering::Relaxed), detail_max(), budgets, window_lines) && (!budgets || type_open)
}

/// Whether the open trace window would write a message's line (pure; [`detail_ms`]'s limits): open, under the session
/// cap, and with `log_budgets` its own lines under [`WINDOW_LINES_MAX`].
fn trace_takes(open: bool, session_lines: u32, session_max: u32, budgets: bool, window_lines: u32) -> bool {
    open && session_lines < session_max && (!budgets || window_lines < WINDOW_LINES_MAX)
}

/// Spec 2026-12-07/01 P3 (live switch `combat_watch`, outside the `net_watch` gate): in combat, a message of a combat type
/// gets one line (combat_watch's budget), unless it is addressed to this game itself or the load detail window logs it.
/// A hit record (0x0F, 0x15) opens the combat window itself (review of spec 01).
fn combat_message(inbound: bool, member: usize, kind: u8, data: usize, len: u32, readable: u32) {
    if !unseamless_core::combat::TRACE_TYPES.contains(&kind) || !crate::solo_rules::live_combat_watch() {
        return;
    }
    // A hit record sent or read opens the combat window first, so the first hit of a field fight is traced on both games.
    if unseamless_core::combat::HIT_RECORD_TYPES.contains(&kind) {
        crate::combat_watch::note_hit_record();
    }
    if !crate::combat_watch::in_combat() {
        return;
    }
    let peer = peek::<u64>(member + MEMBER_STEAM_ID);
    if crate::steam::self_steam_id() == Some(peer) || (crate::solo_rules::live_net_watch() && detail_open(u16::from(kind))) {
        return;
    }
    crate::combat_watch::message_line(inbound, kind, len, &peer_tag(peer), || combat_head(data, len, readable));
}

/// One message to or from a member. `len` is the message's length (counted and printed); `readable` is how
/// many bytes at `data` may be read for the line's head (a send: the same; a read: no more than the
/// handler's buffer).
fn on_message(inbound: bool, member: usize, kind: u32, data: usize, len: u32, readable: u32) {
    combat_message(inbound, member, (kind & 0xff) as u8, data, len, readable);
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
    // Spec 2026-12-07c/11 (`log_budgets`): messages to this game itself and message 0x26 are counted in the open window.
    if let Some(why) = untraced(crate::solo_rules::live_log_budgets(), peer, crate::steam::self_steam_id(), kind) {
        if let Ok(mut g) = DETAIL.try_lock()
            && let Some(d) = g.as_mut()
            && Instant::now() < d.until
        {
            d.trace.count(why, peer, len);
        }
        return;
    }
    if let Some(ms) = detail_ms(u16::from(kind)) {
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
    // Spec 2026-12-08/14 decision 1 (`log_budgets`): our own frames of tag 0x55 (1.9 MB of build 24's host trace) are
    // counted in the open window, never traced one by one.
    if side_counted(crate::solo_rules::live_log_budgets(), tag) {
        if let Ok(mut g) = DETAIL.try_lock()
            && let Some(d) = g.as_mut()
            && Instant::now() < d.until
        {
            d.trace.count_side(bytes.len() as u32);
        }
        return;
    }
    if let Some(ms) = detail_ms(SIDE_BASE + u16::from(tag)) {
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

/// Whether a side-channel frame is counted, not traced (pure): tag 0x55 with `log_budgets`.
fn side_counted(budgets: bool, tag: u8) -> bool {
    budgets && tag == SIDE_COUNTED_TAG
}

/// The per-member read's trampoline: manager, member, type, buffer, then on the stack the size and the in-world flag.
type ReadFn = extern "win64" fn(usize, usize, u32, usize, u32, u8) -> u32;
/// The arguments [`gate_read`] forwards, for its row of `hook::RETN_ARITY` (PORT item 107).
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const READ_FORWARDS: usize = <ReadFn as crate::hook::Arity>::ARGS;

/// The game's Lua event message (16 bytes: family, event id, two arguments; the sender `0x140CA0360`, the reader
/// `0x140C9B5A0` through the any-member poll `0x140CB1F70`). docs/plans/2026-12-07b/02-boss-clear-keeps-session.md.
const LUA_EVENT: u8 = 0x0e;

/// The family and event id of a Lua event message at `data` with `len` bytes, `readable` of them the caller's (never
/// more than 8 bytes read).
fn lua_event_at(kind: u32, data: usize, len: u32, readable: u32) -> Option<(u32, u32)> {
    if (kind & 0xff) as u8 != LUA_EVENT || len.min(readable) < 8 {
        return None;
    }
    let head: Vec<u8> = (0..8).map(|i| peek::<u8>(data + i)).collect();
    unseamless_core::boss_clear::lua_event(&head)
}

/// The two arguments of a Lua event message (bytes 8..16: argument 1, argument 2), when the message and the readable
/// buffer hold all 16 bytes (docs/plans/2026-12-08/09-the-games-own-banners.md research R-e: the grace touch's argument
/// 1 is the grace's entity, the boss kill's the boss's entity and its argument 2 the felled banner row).
fn lua_event_args_at(data: usize, len: u32, readable: u32) -> Option<(u32, u32)> {
    if len.min(readable) < 16 {
        return None;
    }
    let tail: Vec<u8> = (8..16).map(|i| peek::<u8>(data + i)).collect();
    let (a1, a2) = (u32::from_le_bytes(tail[0..4].try_into().ok()?), u32::from_le_bytes(tail[4..8].try_into().ok()?));
    Some((a1, a2))
}

/// Whether a Lua event is one game_banner keeps (the grace touch, the boss kill): only those read their arguments.
fn banner_event(family: u32, id: u32) -> bool {
    family == unseamless_core::banners::FAMILY && (id == unseamless_core::banners::EVENT_TOUCH || id == unseamless_core::banners::EVENT_KILL)
}

/// What the per-member read answers its caller (pure): the original's length, or 0 for a Lua event message `drop` takes
/// (the game's read has consumed it, so its buffer chunk is free; no handler sees it).
fn answered_len(len: u32, kind: u32, event: Option<(u32, u32)>, drop: impl FnOnce(u32, u32) -> bool) -> u32 {
    match event {
        Some((family, id)) if len != 0 && (kind & 0xff) as u8 == LUA_EVENT && drop(family, id) => 0,
        _ => len,
    }
}

/// When this game last read a message of one type from one member, the read's caller (rva), and its rate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ReadNote {
    pub last: Instant,
    pub caller_rva: usize,
    /// Reads per second over the last full window of [`WINDOW`] (0 before the first window ends).
    pub per_s: f32,
    /// Closed windows in a row that were steady (`unseamless_core::boss_clear::steady_window`); 0 after a burst or a hole.
    pub steady: u32,
    this_window: u32,
    window_from: Instant,
    /// The longest time between two reads in the open window.
    gap_max: Duration,
}

/// The read notes of every (member, type) (pure over the times given; kept small: cleared past [`READ_BOOK_MAX`];
/// emptied when this game enters or leaves a session).
#[derive(Default)]
pub(crate) struct ReadBook {
    notes: HashMap<(u64, u8), ReadNote>,
}

const READ_BOOK_MAX: usize = 512;

impl ReadBook {
    pub(crate) fn note(&mut self, peer: u64, kind: u8, now: Instant, caller_rva: usize) {
        if self.notes.len() >= READ_BOOK_MAX && !self.notes.contains_key(&(peer, kind)) {
            self.notes.clear();
        }
        let n = self.notes.entry((peer, kind)).or_insert(ReadNote {
            last: now,
            caller_rva,
            per_s: 0.0,
            steady: 0,
            this_window: 0,
            window_from: now,
            gap_max: Duration::ZERO,
        });
        // The time since the last read belongs to the window this read may close.
        n.gap_max = n.gap_max.max(now.saturating_duration_since(n.last));
        let span = now.saturating_duration_since(n.window_from);
        if span >= WINDOW {
            n.per_s = n.this_window as f32 / span.as_secs_f32();
            n.steady = if unseamless_core::boss_clear::steady_window(n.per_s, n.gap_max) { n.steady.saturating_add(1) } else { 0 };
            n.this_window = 0;
            n.window_from = now;
            n.gap_max = Duration::ZERO;
        }
        n.this_window += 1;
        n.last = now;
        n.caller_rva = caller_rva;
    }

    /// How long ago the last read of `kind` from `peer` was, and its caller (rva).
    pub(crate) fn age(&self, peer: u64, kind: u8, now: Instant) -> Option<(Duration, usize)> {
        self.notes.get(&(peer, kind)).map(|n| (now.saturating_duration_since(n.last), n.caller_rva))
    }

    pub(crate) fn snapshot(&self) -> Vec<((u64, u8), ReadNote)> {
        self.notes.iter().map(|(k, v)| (*k, *v)).collect()
    }

    /// A new session: no note of an older one is kept.
    pub(crate) fn clear(&mut self) {
        self.notes.clear();
    }
}

static READS: Mutex<Option<ReadBook>> = Mutex::new(None);

/// How long ago this game last read a message of `kind` from `steam_id`, and that read's caller (rva).
pub(crate) fn read_age(steam_id: u64, kind: u8) -> Option<(Duration, usize)> {
    READS.try_lock().ok().and_then(|g| g.as_ref().and_then(|b| b.age(steam_id, kind, Instant::now())))
}

/// Every (member, type) read note (the unread guard's view).
pub(crate) fn read_notes() -> Vec<((u64, u8), ReadNote)> {
    READS.try_lock().ok().and_then(|g| g.as_ref().map(ReadBook::snapshot)).unwrap_or_default()
}

/// The Lua event lines: the first [`EVENT_LINES_PER_ID`] per (direction, family, id) in a session, then a count per id
/// each window (pure; the death spam is about 120 a second). Started over when this game enters or leaves a session.
#[derive(Default)]
pub(crate) struct EventLines {
    lines: HashMap<(bool, u32, u32), u32>,
    window: HashMap<(u32, u32), u32>,
}

const EVENT_LINES_PER_ID: u32 = 20;
const EVENT_IDS_MAX: usize = 256;

impl EventLines {
    /// One event; true to write its own line.
    pub(crate) fn note(&mut self, inbound: bool, family: u32, id: u32) -> bool {
        // Past 256 ids a new id gets no lines of its own, but it is still counted each window.
        let own_line = if self.lines.len() >= EVENT_IDS_MAX && !self.lines.contains_key(&(inbound, family, id)) {
            false
        } else {
            let n = self.lines.entry((inbound, family, id)).or_insert(0);
            *n += 1;
            *n <= EVENT_LINES_PER_ID
        };
        if own_line {
            return true;
        }
        if self.window.len() < 64 || self.window.contains_key(&(family, id)) {
            *self.window.entry((family, id)).or_insert(0) += 1;
        }
        false
    }

    /// The counts of the ids past their own lines since the last call, sorted.
    pub(crate) fn take_window(&mut self) -> Vec<((u32, u32), u32)> {
        let mut v: Vec<((u32, u32), u32)> = self.window.drain().collect();
        v.sort();
        v
    }
}

static EVENTS: Mutex<Option<EventLines>> = Mutex::new(None);
static EVENT_COUNT_LINES: AtomicU32 = AtomicU32::new(0);
const EVENT_COUNT_LINES_MAX: u32 = 300;

/// A Lua event in or out: its line (the first 20 per id), with `boss_clear_watch` or `net_watch` on.
fn on_lua_event(inbound: bool, peer: u64, family: u32, id: u32) {
    // 2026-12-08 (docs/plans/2026-12-08/01, PORT item 143): this game's death chain sends (4063, 4090, 4042) for boss_rules'
    // death driver, whatever the switches say (a try_lock and a few compares).
    if !inbound {
        crate::boss_rules::note_chain_send(family, id);
    }
    // docs/plans/2026-12-09b/04 decision 2 (PORT item 173): the guest's touch event 4058 opens the host's window for the
    // game's "Summoning cooperator..." (a few compares and an atomic; the window itself only on that event).
    crate::sign_watch::on_lua_event(inbound, family, id);
    if !(crate::solo_rules::live_boss_clear_watch() || crate::solo_rules::live_net_watch()) {
        return;
    }
    let write = EVENTS.try_lock().ok().is_some_and(|mut g| g.get_or_insert_with(EventLines::default).note(inbound, family, id));
    if write {
        log::info!("net_trace: 0x0e {} {}: family {family:#x} id {id} ({id:#x})", if inbound { "in" } else { "out" }, peer_tag(peer));
    }
}

/// The per-member read, wrapped: forwards every argument (two on the stack) and logs a message it returned.
fn gate_read(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook's saved registers at the function's entry: rcx manager, rdx member, r8d type, r9 buffer,
    // [rsp+0x28] size, [rsp+0x30] in-world flag (rsp = the return address).
    let (mgr, member, kind, buf, size, flag, ret) = unsafe {
        let r = &*regs;
        (r.rcx as usize, r.rdx as usize, r.r8 as u32, r.r9 as usize, r.get_stack(5) as u32, r.get_stack(6) as u8, r.get_stack(0) as usize)
    };
    // Spec 2026-12-28/07 (`scene_net_drain`): the game's own read gets the effect messages scene_drain read away for it during
    // a scene first, then the queue again. They were counted when they were read.
    let ours = crate::scene_drain::ours();
    if !ours
        && let Some(len) = catch_unwind(AssertUnwindSafe(|| {
            crate::scene_drain::hand_back(|| peek::<u64>(member + MEMBER_STEAM_ID), kind, buf, size)
        }))
        .ok()
        .flatten()
    {
        return len as usize;
    }
    // SAFETY: the byte-checked original, called with its own arguments.
    let len = unsafe { std::mem::transmute::<usize, ReadFn>(ori)(mgr, member, kind, buf, size, flag) };
    // Spec 2026-12-07b/04 item 1 (`hook_timing`): this hook's own part, timed until it returns.
    let _timer = crate::net_watch::HookTimer::start(crate::net_watch::HookSlot::TraceRead);
    if len != 0 {
        // The read's age per member and type, and its caller, for the unread guard and the boss-clear samples (any
        // switch: a try_lock and a map entry per message read).
        let _ = catch_unwind(AssertUnwindSafe(|| {
            let peer = peek::<u64>(member + MEMBER_STEAM_ID);
            let base = BASE.load(Ordering::Relaxed);
            let rva = if base != 0 && ret > base { ret - base } else { 0 };
            if let Ok(mut g) = READS.try_lock() {
                g.get_or_insert_with(ReadBook::default).note(peer, (kind & 0xff) as u8, Instant::now(), rva);
            }
            // Spec 2026-12-09b/12 (PORT item 181): a spirit create (0x4E) polled for the reader's probe line.
            if kind & 0xff == 0x4e {
                crate::spirit_share::note_poll(peer, len);
            }
        }));
    }
    // A Lua event read from another game: its line, and a session member's departure event dropped (boss_clear).
    let event = if len != 0 { catch_unwind(AssertUnwindSafe(|| lua_event_at(kind, buf, len, size))).ok().flatten() } else { None };
    // Spec 2026-12-08/09: a grace touch or boss kill read here (game_banner.rs); one read from this game's own slot is
    // its own.
    if let Some((family, id)) = event
        && banner_event(family, id)
    {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            if let Some((a1, a2)) = lua_event_args_at(buf, len, size) {
                let peer = peek::<u64>(member + MEMBER_STEAM_ID);
                let own = crate::steam::self_steam_id() == Some(peer);
                crate::game_banner::on_lua_event(own, peer, family, id, a1, a2);
            }
        }));
    }
    let len = answered_len(len, kind, event, |family, id| {
        catch_unwind(AssertUnwindSafe(|| {
            let peer = peek::<u64>(member + MEMBER_STEAM_ID);
            on_lua_event(true, peer, family, id);
            crate::boss_clear::drop_read(peer, family, id)
        }))
        .unwrap_or(false)
    });
    if is_cutscene_end(len, kind)
        && let Ok(mut g) = LAST_HOST_END.try_lock()
    {
        *g = Some(Instant::now());
    }
    // A cutscene start read by this game (the guest): its message and the guest's wait slot (live switch
    // `melina_watch`, cutscene_watch.rs; docs/plans/2026-12-05b/05-melina-torrent-probes.md).
    // Spec 2026-12-08/04 decision 3 (`intro_far_none`): a guest far from the host's boss start answers its 0x68 with 0,
    // so the game never queues or plays it.
    let len = if is_cutscene_start(len, kind)
        && catch_unwind(AssertUnwindSafe(|| crate::boss_intro::drop_0x68(peek::<u64>(member + MEMBER_STEAM_ID), buf, len.min(size)))).unwrap_or(false)
    {
        0
    } else {
        len
    };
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
    if ours && len != 0 {
        let _ = catch_unwind(AssertUnwindSafe(|| crate::scene_drain::took(peek::<u64>(member + MEMBER_STEAM_ID), kind, buf, len)));
    }
    // Spec 2026-12-07/01 (`combat_watch`): this read's thread, and a 0x04 read's records for the watched enemies (not
    // scene_drain's own reads: nobody applies those).
    let _ = catch_unwind(|| {
        if ours {
            return;
        }
        if len != 0 && (kind & 0xff) as u8 == SYNC_RECORDS {
            crate::combat_watch::on_sync_read(buf, len, len.min(size));
        } else {
            crate::combat_watch::note_read_thread();
        }
    });
    if len != 0 {
        // A throw start (0x12) read after a parry claim from that member (claim_watch.rs; only while a claim is open).
        let _ = catch_unwind(AssertUnwindSafe(|| crate::claim_watch::on_game_message(true, peek::<u64>(member + MEMBER_STEAM_ID), kind)));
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
            crate::hook::place_jmp_back(
                "net_trace: SEND_OFFSET",
                send,
                |regs: *mut Registers| {
                    // Spec 2026-12-07b/04 item 1 (`hook_timing`): the whole callback.
                    let _timer = crate::net_watch::HookTimer::start(crate::net_watch::HookSlot::TraceSend);
                    let r = &*regs;
                    let (member, kind, data, len) = (r.rdx as usize, r.r8 as u32, r.r9 as usize, r.get_stack(5) as u32);
                    // Spec 2026-12-07/01 (`combat_watch`): the send's type to the hit open on this thread, if any.
                    let rsp = r.rsp;
                    let _ = catch_unwind(|| crate::combat_watch::on_send(rsp, (kind & 0xff) as u8));
                    // A send's length is the caller's own data length.
                    let _ = catch_unwind(AssertUnwindSafe(|| on_message(false, member, kind, data, len, len)));
                    // The 0x04 messages one receiver gets, for enemy_sync's 5 s line (atomics only).
                    let _ = catch_unwind(AssertUnwindSafe(|| crate::enemy_sync::on_send(member, kind, data, len)));
                    // A riposte's throw start (0x12) after a parry claim (claim_watch.rs; a try_lock and a push, only
                    // while a claim is open).
                    let _ = catch_unwind(AssertUnwindSafe(|| {
                        crate::claim_watch::on_game_message(false, peek::<u64>(member + MEMBER_STEAM_ID), kind)
                    }));
                    // A Lua event sent to a member: its line (docs/plans/2026-12-07b/02-boss-clear-keeps-session.md).
                    let _ = catch_unwind(AssertUnwindSafe(|| {
                        if let Some((family, id)) = lua_event_at(kind, data, len, len) {
                            on_lua_event(false, peek::<u64>(member + MEMBER_STEAM_ID), family, id);
                            // Spec 2026-12-08/09: this game's grace touch and boss kill (game_banner.rs).
                            if banner_event(family, id)
                                && let Some((a1, a2)) = lua_event_args_at(data, len, len)
                            {
                                crate::game_banner::on_lua_event(true, peek::<u64>(member + MEMBER_STEAM_ID), family, id, a1, a2);
                            }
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
    match unsafe { crate::hook::place_retn("net_trace: READ_OFFSET", read, gate_read, CallbackOption::None, HookFlags::empty()) } {
        Ok(h) => {
            std::mem::forget(h);
            crate::scene_drain::read_hooked();
            log::info!("net_trace: the session's per-member read hooked at {read:#x}");
        }
        Err(e) => log::warn!("net_trace: read hook failed: {e:?}"),
    }
}

/// Every frame on the game thread: the per-type summary, and a detail window at each session change.
pub fn tick() {
    let _ = catch_unwind(AssertUnwindSafe(frame));
    let _ = catch_unwind(AssertUnwindSafe(event_window));
}

static EVENT_WINDOW: Mutex<Option<Instant>> = Mutex::new(None);
/// Whether this game was in a session at the last frame (0 unknown, 1 out, 2 in).
static EVENT_SESSION: AtomicU32 = AtomicU32::new(0);

/// The session code [`EVENT_SESSION`] keeps (pure).
fn session_code(in_session: bool) -> u32 {
    if in_session { 2 } else { 1 }
}

/// Every frame: on entering or leaving a session the Lua event lines and the read notes start over (a rejoin in the same
/// game run gets its own first 20 lines per id, and the unread guard never reads an older session's reads); every
/// [`WINDOW`]: the Lua events past their own lines, counted per id (one line, capped).
fn event_window() {
    let lobby = crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state);
    let code = session_code(matches!(lobby, Some(LobbyState::Host | LobbyState::Client)));
    // Spec 2026-12-08/14 decision 5: the crash filter's guard re-checks faster while a session is on.
    crate::crashdump::note_session(code == 2);
    if EVENT_SESSION.load(Ordering::Relaxed) != code
        && let (Ok(mut events), Ok(mut reads)) = (EVENTS.try_lock(), READS.try_lock())
    {
        *events = Some(EventLines::default());
        if let Some(book) = reads.as_mut() {
            book.clear();
        }
        EVENT_SESSION.store(code, Ordering::Relaxed);
    }
    let now = Instant::now();
    let Ok(mut start) = EVENT_WINDOW.try_lock() else { return };
    let began = *start.get_or_insert(now);
    if now - began < WINDOW {
        return;
    }
    *start = Some(now);
    let counts = EVENTS.try_lock().ok().map(|mut g| g.get_or_insert_with(EventLines::default).take_window()).unwrap_or_default();
    if counts.is_empty() || !crate::door_watch::take_line(&EVENT_COUNT_LINES, EVENT_COUNT_LINES_MAX, "net_trace: 0x0e counts") {
        return;
    }
    let text: Vec<String> = counts.iter().map(|((f, id), n)| format!("{id} ({f:#x}) x{n}")).collect();
    log::info!("net_trace: 0x0e per id over {:.1} s: {}", (now - began).as_secs_f32(), text.join(", "));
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
    let budgets = crate::solo_rules::live_log_budgets();
    if budgets {
        close_window();
    }
    let now = Instant::now();
    let Ok(mut start) = WINDOW_START.lock() else { return };
    let began = *start.get_or_insert(now);
    if now - began < WINDOW {
        return;
    }
    *start = Some(now);
    let counts = COUNTS.lock().ok().and_then(|mut g| g.take()).unwrap_or_default();
    if !matches!(lobby, Some(LobbyState::Host | LobbyState::Client)) {
        // Spec 2026-12-08/14: a session's sums end with it (the next session's first lines are written at once).
        if let Ok(mut acc) = STEADY.try_lock() {
            *acc = None;
        }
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
    // Review of spec 2026-12-08/14: a member and direction with no message for a whole window (a member that left, or a
    // link restarting) writes what it had summed and is forgotten, so a rejoin in place writes its first line at once
    // with the new link's counts only.
    if budgets
        && let Ok(mut guard) = STEADY.try_lock()
        && let Some(acc) = guard.as_mut()
    {
        for (key, list, over) in drop_quiet(acc, &keys, now) {
            log::info!(
                "net: messages {} {} over {over:.1} s — {}; then none for a window (forgotten until it sends again)",
                if key.1 { "read from" } else { "sent to" },
                peer_tag(key.0),
                counts_text(&list)
            );
        }
    }
    if keys.is_empty() {
        return;
    }
    // Review of spec 2026-12-07c/11: these 2 s per-member counts stay as build 23 wrote them (the spec's volume cuts do
    // not name them, and the combat plan 2026-12-07/01 reads its per-2 s rates from them).
    // Spec 2026-12-08/14 decision 1 (`log_budgets`): the counts are summed per member and direction and written when a
    // type new to that member this session shows, else every 30 s (build 24: every 2 s, about 1.4 MB a session); the
    // line's "over N s" is the summed time.
    for key in keys {
        let mut list = by_peer.remove(&key).unwrap_or_default();
        list.sort();
        let mut over = (now - began).as_secs_f32();
        if budgets {
            let Ok(mut guard) = STEADY.try_lock() else { return };
            let acc = guard.get_or_insert_with(HashMap::new).entry(key).or_insert_with(|| PeerSums::new(began));
            let Some(sums) = acc.add(&list, now) else { continue };
            list = sums;
            over = (now - acc.taken_from).as_secs_f32();
            acc.taken_from = now;
        }
        log::info!(
            "net: messages {} {} over {:.1} s — {}",
            if key.1 { "read from" } else { "sent to" },
            peer_tag(key.0),
            over,
            counts_text(&list)
        );
    }
}

/// A member's counts as the `net: messages` line lists them (pure).
fn counts_text(list: &[TypeCount]) -> String {
    let text: Vec<String> = list
        .iter()
        .map(|(k, n, b)| if *k >= SIDE_BASE { format!("side {:#04x} x{n} {b} B", k - SIDE_BASE) } else { format!("{k:#04x} x{n} {b} B") })
        .collect();
    text.join(", ")
}

/// Review of spec 2026-12-08/14: the summed members with no message in this window (`present`: the ones with some) are
/// dropped; each that still held counts gives them back with the seconds they cover (pure apart from the clock value).
fn drop_quiet(
    acc: &mut HashMap<(u64, bool), PeerSums>,
    present: &[(u64, bool)],
    now: Instant,
) -> Vec<((u64, bool), Vec<TypeCount>, f32)> {
    let quiet: Vec<(u64, bool)> = acc.keys().copied().filter(|k| !present.contains(k)).collect();
    let mut out = Vec::new();
    for key in quiet {
        let Some(mut p) = acc.remove(&key) else { continue };
        if !p.sums.is_empty() {
            let list: Vec<TypeCount> = std::mem::take(&mut p.sums).into_iter().map(|(k, (n, b))| (k, n, b)).collect();
            out.push((key, list, now.saturating_duration_since(p.taken_from).as_secs_f32()));
        }
    }
    out.sort_by_key(|(k, _, _)| *k);
    out
}

/// Spec 2026-12-08/14: one member and direction's summed counts between its lines.
struct PeerSums {
    /// (type) -> (messages, bytes) since the last line.
    sums: std::collections::BTreeMap<u16, (u32, u64)>,
    /// The types seen from or to this member this session (a new one writes the line at once).
    types: std::collections::BTreeSet<u16>,
    /// When the summed time began (the last line, or the first window).
    taken_from: Instant,
    /// The line's gate (keyed by the number of types seen).
    steady: unseamless_core::log_budget::Steady,
    /// The gate's clock origin.
    origin: Instant,
}

impl PeerSums {
    fn new(began: Instant) -> Self {
        Self {
            sums: Default::default(),
            types: Default::default(),
            taken_from: began,
            steady: Default::default(),
            origin: began,
        }
    }

    /// One 2 s window's counts added (pure apart from the clock values passed): Some(the summed list) when the line is
    /// due (a new type, or [`STEADY_SECS`](unseamless_core::log_budget::STEADY_SECS) since the last), the sums then
    /// start over.
    fn add(&mut self, list: &[TypeCount], now: Instant) -> Option<Vec<TypeCount>> {
        for (k, n, b) in list {
            let e = self.sums.entry(*k).or_default();
            e.0 += n;
            e.1 += b;
            // A member's types are few (one byte each, side tags at 0x100+); bounded anyway.
            if self.types.len() < 600 {
                self.types.insert(*k);
            }
        }
        let at = now.saturating_duration_since(self.origin).as_secs_f64();
        if !self.steady.due(self.types.len() as u64, at, unseamless_core::log_budget::STEADY_SECS) {
            return None;
        }
        Some(std::mem::take(&mut self.sums).into_iter().map(|(k, (n, b))| (k, n, b)).collect())
    }
}

/// The summed counts per (member, inbound) while a session is on.
static STEADY: Mutex<Option<HashMap<(u64, bool), PeerSums>>> = Mutex::new(None);

/// Whether a member's counts get a line in the per-peer summary (pure): not this game's own slot.
fn listed_peer(peer: u64, own: Option<u64>) -> bool {
    own != Some(peer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_touch_and_the_kill_read_their_arguments() {
        assert!(banner_event(0x36, 0xFEF));
        assert!(banner_event(0x36, 0xFD2));
        assert!(!banner_event(0x36, 0xFD3));
        assert!(!banner_event(0x37, 0xFD2));
        // A message shorter than 16 bytes (or a short buffer) gives no arguments, without a read.
        assert_eq!(lua_event_args_at(0, 12, 16), None);
        assert_eq!(lua_event_args_at(0, 16, 8), None);
        let m: [u32; 4] = [0x36, 0xFEF, 1_042_361_951, 0];
        assert_eq!(lua_event_args_at(m.as_ptr() as usize, 16, 16), Some((1_042_361_951, 0)));
    }

    #[test]
    fn a_dropped_departure_reads_as_nothing() {
        let drop_leave = |f: u32, id: u32| (f, id) == (0x36, 0xFD3);
        assert_eq!(answered_len(16, 0x0e, Some((0x36, 0xFD3)), drop_leave), 0, "the departure: nothing read");
        assert_eq!(answered_len(16, 0x0e, Some((0x36, 0xFDF)), drop_leave), 16, "another event passes");
        assert_eq!(answered_len(16, 0x0e, None, drop_leave), 16, "no head: passes");
        assert_eq!(answered_len(0, 0x0e, Some((0x36, 0xFD3)), drop_leave), 0, "nothing read stays nothing");
        assert_eq!(answered_len(16, 0x01, Some((0x36, 0xFD3)), drop_leave), 16, "another type never asks");
        assert_eq!(answered_len(16, 0x1_000e, Some((0x36, 0xFD3)), drop_leave), 0, "the type is the low byte");
        let mut asked = false;
        let _ = answered_len(76, 0x01, Some((0x36, 0xFD3)), |_, _| {
            asked = true;
            true
        });
        assert!(!asked, "the drop is asked only for a Lua event");
    }

    #[test]
    fn read_ages_are_kept_per_member_and_type() {
        let t0 = Instant::now();
        let mut book = ReadBook::default();
        book.note(1, 0x01, t0, 0x3a43d9);
        book.note(1, 0x18, t0 + Duration::from_millis(500), 0xcb1fc3);
        book.note(2, 0x01, t0 + Duration::from_secs(1), 0x3a43d9);
        let now = t0 + Duration::from_secs(4);
        assert_eq!(book.age(1, 0x01, now), Some((Duration::from_secs(4), 0x3a43d9)));
        assert_eq!(book.age(1, 0x18, now), Some((Duration::from_millis(3500), 0xcb1fc3)));
        assert_eq!(book.age(2, 0x01, now), Some((Duration::from_secs(3), 0x3a43d9)));
        assert_eq!(book.age(2, 0x18, now), None, "never read");
        // The rate: 60 reads in the first 2 s, then one more after the window closed.
        let mut book = ReadBook::default();
        for i in 0..60 {
            book.note(1, 0x01, t0 + Duration::from_millis(i * 33), 1);
        }
        book.note(1, 0x01, t0 + Duration::from_secs(2), 1);
        let note = book.snapshot()[0].1;
        assert!((note.per_s - 30.0).abs() < 0.5, "{}", note.per_s);
    }

    /// Review of the guard: a steady per-frame read counts its windows in a row; a burst or a hole starts the count over.
    #[test]
    fn a_read_window_is_steady_only_without_a_hole() {
        let t0 = Instant::now();
        let mut book = ReadBook::default();
        let mut at = t0;
        // 60 a second for a little over 6 s: three closed windows, all steady.
        for _ in 0..400 {
            book.note(1, 0x01, at, 1);
            at += Duration::from_millis(16);
        }
        assert_eq!(book.snapshot()[0].1.steady, 3);
        // A 1.5 s hole, then reads again: the window it closes is not steady.
        at += Duration::from_millis(1500);
        for _ in 0..200 {
            book.note(1, 0x01, at, 1);
            at += Duration::from_millis(16);
        }
        let note = book.snapshot()[0].1;
        assert!(note.steady <= 1, "the count started over: {}", note.steady);
        // A burst type: 240 reads in 2 s, then 4 s of nothing, then a read.
        let mut book = ReadBook::default();
        let mut at = t0;
        for _ in 0..2 {
            for _ in 0..240 {
                book.note(2, 0x02, at, 1);
                at += Duration::from_millis(8);
            }
            at += Duration::from_secs(4);
        }
        book.note(2, 0x02, at, 1);
        assert_eq!(book.snapshot()[0].1.steady, 0);
        book.clear();
        assert!(book.snapshot().is_empty());
    }

    #[test]
    fn a_session_change_is_told_apart() {
        assert_ne!(session_code(true), session_code(false));
        assert_ne!(session_code(false), 0, "the first frame always starts the lines over");
    }

    #[test]
    fn lua_event_lines_are_capped_per_id_then_counted() {
        let mut lines = EventLines::default();
        for _ in 0..EVENT_LINES_PER_ID {
            assert!(lines.note(true, 0x36, 0xFD3));
        }
        assert!(!lines.note(true, 0x36, 0xFD3), "past its own lines");
        assert!(lines.note(false, 0x36, 0xFD3), "the other direction has its own lines");
        assert!(!lines.note(true, 0x36, 0xFD3));
        assert_eq!(lines.take_window(), vec![((0x36, 0xFD3), 2)]);
        assert!(lines.take_window().is_empty(), "a window is counted once");
        // Past 256 ids a new id has no lines of its own but is still counted.
        let mut lines = EventLines::default();
        for id in 0..EVENT_IDS_MAX as u32 {
            assert!(lines.note(true, 0x36, id));
        }
        assert!(!lines.note(true, 0x36, 0xFFFF));
        assert_eq!(lines.take_window(), vec![((0x36, 0xFFFF), 1)]);
    }

    /// Spec 2026-12-07c/11 decision 2 (`log_budgets`): a message to or from this game's own Steam id is counted in the
    /// window, never traced; the switch off traces it as build 23 did; another member's message is traced.
    #[test]
    fn self_messages_are_counted_not_traced() {
        assert_eq!(untraced(true, 7, Some(7), 0x36), Some(Untraced::Own));
        assert_eq!(untraced(true, 7, Some(7), 0x26), Some(Untraced::Own), "own first");
        assert_eq!(untraced(true, 8, Some(7), 0x36), None, "another member: traced");
        assert_eq!(untraced(true, 8, None, 0x36), None, "own id not known yet: traced");
        assert_eq!(untraced(false, 7, Some(7), 0x36), None, "switch off: build 23");
        let mut w = TraceWindow::default();
        w.count(Untraced::Own, 7, 96);
        w.count(Untraced::Own, 7, 4);
        let line = w.summary(3, |p| format!("peer-{p}")).unwrap();
        assert!(line.starts_with("net_trace: window 3: 2 messages to this game itself (not traced, 100 B); 0x26 x0 (0 bytes)"), "{line}");
    }

    /// Spec 2026-12-07c/11 decision 2: message 0x26 is counted per window and member (count, bytes), one summary line.
    #[test]
    fn message_0x26_counted_per_window() {
        assert_eq!(untraced(true, 8, Some(7), 0x26), Some(Untraced::PerWindow));
        assert_eq!(untraced(false, 8, Some(7), 0x26), None);
        let mut w = TraceWindow::default();
        assert_eq!(w.summary(1, |p| format!("peer-{p}")), None, "nothing counted: no line");
        for _ in 0..3 {
            w.count(Untraced::PerWindow, 8, 8);
        }
        w.count(Untraced::PerWindow, 9, 8);
        assert_eq!(
            w.summary(1, |p| format!("peer-{p}")).as_deref(),
            Some(
                "net_trace: window 1: 0 messages to this game itself (not traced, 0 B); 0x26 x4 (32 bytes) per member [peer-8 x3 24 B, peer-9 x1 8 B]; 0 lines over the window's 1000"
            )
        );
        // The members stay bounded.
        let mut w = TraceWindow::default();
        for p in 0..40u64 {
            w.count(Untraced::PerWindow, p, 8);
        }
        assert_eq!(w.per_member.len(), 16);
    }

    /// Spec 2026-12-07c/11 decision 1: a trace window writes its lines (spec 2026-12-08/14: 1000, build 24 3000), one cap
    /// line, then counts the rest; the session safety cap is 60,000 (build 23: 40,000).
    #[test]
    fn window_budget() {
        let mut w = TraceWindow::default();
        for _ in 0..WINDOW_LINES_MAX {
            assert_eq!(w.admit(), TraceAdmit::Write);
        }
        assert_eq!(w.admit(), TraceAdmit::Cap);
        assert_eq!(w.admit(), TraceAdmit::Skip);
        assert_eq!(w.over, 2);
        assert!(w.summary(5, |p| format!("{p}")).unwrap().ends_with("2 lines over the window's 1000"));
        assert_eq!(WINDOW_LINES_MAX, 1000);
        assert_eq!(TraceWindow::default().admit(), TraceAdmit::Write, "a new window starts over");
        assert_eq!((DETAIL_MAX, DETAIL_SAFETY_MAX), (40_000, 60_000));
    }

    /// Cross review of build 24: combat_message leaves a message to the trace only when the trace takes it: past build
    /// 23's 40,000 the trace goes on to 60,000 with `log_budgets` (no second line), and a window past its 3000 lines no
    /// longer traces (combat_watch writes the line).
    #[test]
    fn the_trace_takes_a_combat_message_only_under_the_same_limits_as_its_lines() {
        assert!(trace_takes(true, 45_000, DETAIL_SAFETY_MAX, true, 10), "past build 23's cap the budgeted trace still writes it");
        assert!(!trace_takes(true, DETAIL_SAFETY_MAX, DETAIL_SAFETY_MAX, true, 10));
        assert!(!trace_takes(true, 10, DETAIL_SAFETY_MAX, true, WINDOW_LINES_MAX), "a full window: combat_watch's line");
        assert!(trace_takes(true, 10, DETAIL_SAFETY_MAX, true, WINDOW_LINES_MAX - 1));
        assert!(trace_takes(true, 10, DETAIL_MAX, false, WINDOW_LINES_MAX + 5), "no window budget without log_budgets (build 23)");
        assert!(!trace_takes(true, DETAIL_MAX, DETAIL_MAX, false, 0));
        assert!(!trace_takes(false, 0, DETAIL_MAX, true, 0));
        // The window's lines are the ones its admit counts.
        let mut w = TraceWindow::default();
        for _ in 0..WINDOW_LINES_MAX {
            w.admit();
        }
        assert!(!trace_takes(true, 0, DETAIL_SAFETY_MAX, true, w.lines));
    }

    /// Spec 2026-12-08/14 decision 1: a message type writes its first 100 lines of a window, then the window's one
    /// type-cap line and its count in the summary; other types go on; the window's own 1000 still holds.
    #[test]
    fn a_type_has_its_own_lines_in_a_window() {
        let mut w = TraceWindow::default();
        for _ in 0..TRACE_TYPE_LINES {
            assert_eq!(w.admit_kind(0x36), TraceAdmit::Write);
        }
        assert!(!w.type_open(0x36) && w.type_open(0x03));
        assert_eq!(w.admit_kind(0x36), TraceAdmit::TypeCap);
        assert_eq!(w.admit_kind(0x36), TraceAdmit::Skip);
        assert_eq!(w.admit_kind(0x03), TraceAdmit::Write, "another type goes on");
        assert_eq!(w.lines, TRACE_TYPE_LINES + 1, "the counted lines are not the window's");
        let line = w.summary(4, |p| format!("{p}")).unwrap();
        assert!(line.ends_with("0 lines over the window's 1000; past 100 lines of their type [0x36 x2]"), "{line}");
        let mut w = TraceWindow::default();
        for k in 0..10u16 {
            for _ in 0..TRACE_TYPE_LINES {
                w.admit_kind(k);
            }
        }
        assert_eq!(w.admit_kind(0x40), TraceAdmit::Cap, "the window's own cap");
    }

    /// Spec 2026-12-08/14 decision 1: the side channel's tag 0x55 is counted with `log_budgets`, traced without it.
    #[test]
    fn side_tag_0x55_is_counted() {
        assert!(side_counted(true, 0x55));
        assert!(!side_counted(true, 0x43), "another tag is traced");
        assert!(!side_counted(false, 0x55), "switch off: build 23");
        let mut w = TraceWindow::default();
        w.count_side(24);
        w.count_side(38);
        let line = w.summary(2, |p| format!("{p}")).unwrap();
        assert!(line.ends_with("; side channel tag 0x55 x2 (62 B) counted"), "{line}");
        assert_eq!(kind_text(SIDE_BASE + 0x55), "side 0x55");
        assert_eq!(kind_text(0x36), "0x36");
    }

    /// Spec 2026-12-08/14 decision 1: fewer trace windows with `log_budgets`.
    #[test]
    fn fewer_windows_open() {
        assert!(!opens_window(true, "another game finished loading"));
        assert!(!opens_window(true, "the session is now None"));
        assert!(!opens_window(true, "the session is now Some(OnLeaveSession)"));
        assert!(opens_window(true, "the session is now Some(TryToCreateSession)"));
        assert!(opens_window(true, "this game is loading"));
        assert!(opens_window(true, "this player started a trip"));
        assert!(opens_window(true, "another player started a trip"));
        assert!(opens_window(false, "another game finished loading"), "switch off: build 23");
    }

    /// Spec 2026-12-08/14 decision 1: a member's 2 s counts are summed; the line is due at once, on a new type, and
    /// every 30 s, with the sums since its last line.
    #[test]
    fn member_counts_are_summed_between_lines() {
        let t0 = Instant::now();
        let mut p = PeerSums::new(t0);
        let w = |s: u64| t0 + Duration::from_secs(s);
        assert_eq!(p.add(&[(0x01, 10, 100)], w(2)), Some(vec![(0x01, 10, 100)]), "the first line at once");
        assert_eq!(p.add(&[(0x01, 10, 100)], w(4)), None);
        assert_eq!(p.add(&[(0x01, 5, 50)], w(6)), None);
        assert_eq!(p.add(&[(0x01, 1, 10), (0x36, 1, 80)], w(8)), Some(vec![(0x01, 16, 160), (0x36, 1, 80)]), "a new type");
        assert_eq!(p.add(&[(0x36, 1, 80)], w(10)), None, "a known type");
        assert_eq!(p.add(&[(0x01, 1, 10)], w(38)), Some(vec![(0x01, 1, 10), (0x36, 1, 80)]), "30 s");
    }

    #[test]
    fn a_quiet_member_is_forgotten_and_a_rejoin_writes_at_once() {
        let t0 = Instant::now();
        let w = |s: u64| t0 + Duration::from_secs(s);
        let mut acc: HashMap<(u64, bool), PeerSums> = HashMap::new();
        let guest = (9u64, true);
        let p = acc.entry(guest).or_insert_with(|| PeerSums::new(t0));
        assert!(p.add(&[(0x01, 10, 100)], w(2)).is_some(), "its first line");
        assert!(p.add(&[(0x01, 4, 40)], w(4)).is_none(), "summed");
        assert!(drop_quiet(&mut acc, &[guest], w(6)).is_empty(), "still sending: kept");
        // The guest leaves in place: a window with nothing from it.
        let out = drop_quiet(&mut acc, &[], w(8));
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].0, guest);
        assert_eq!(out[0].1, vec![(0x01, 4, 40)], "only the counts since its last line");
        assert!(!acc.contains_key(&guest), "forgotten");
        // It rejoins in place 10 s later: a new entry, its first line at once with the new link's counts alone.
        let p = acc.entry(guest).or_insert_with(|| PeerSums::new(w(18)));
        assert_eq!(p.add(&[(0x01, 3, 30)], w(20)), Some(vec![(0x01, 3, 30)]));
        // A quiet member with nothing summed writes nothing.
        assert!(drop_quiet(&mut acc, &[], w(22)).is_empty());
        assert_eq!(counts_text(&[(0x36, 1, 80), (SIDE_BASE + 0x43, 2, 48)]), "0x36 x1 80 B, side 0x43 x2 48 B");
    }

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
        // Spec 2026-12-07/01 P3: a combat message's 16 bytes, under the same bounds.
        assert_eq!(combat_head_len(320, 320), COMBAT_HEAD_SHOWN + 7);
        assert_eq!(combat_head_len(16, 16), 16);
        assert_eq!(combat_head_len(320, 10), 10);
    }

    /// Spec 2026-12-07/01 P3: the combat types are traced one by one; never one of the per-frame or burst types.
    #[test]
    fn trace_types_are_not_noisy_types() {
        for t in unseamless_core::combat::TRACE_TYPES {
            assert!(!NOISY.contains(&t), "{t:#04x}");
        }
        assert!(NOISY.contains(&SYNC_RECORDS), "0x04 is walked, never traced line by line");
    }

    /// Spec 2026-12-07/01 P4 (research 8): the 0x04 walk on made-up buffers, both record lengths; a walk that does not
    /// end exactly at the message's length is dropped.
    #[test]
    fn a_walk_that_does_not_end_at_the_length_is_dropped() {
        // One record of each length: a negative short (19 bytes) and a non-negative one (35 bytes).
        let mut msg = vec![2u8];
        msg.extend_from_slice(&0x0000_1234u32.to_le_bytes());
        msg.extend_from_slice(&0x0002u16.to_le_bytes());
        msg.push(1);
        msg.extend_from_slice(&[0; 8]);
        msg.extend_from_slice(&0xffffu32.to_le_bytes());
        msg.extend_from_slice(&0x0000_5678u32.to_le_bytes());
        msg.extend_from_slice(&0x0003u16.to_le_bytes());
        msg.push(2);
        msg.extend_from_slice(&[0; 8]);
        msg.extend_from_slice(&0x0010u32.to_le_bytes());
        msg.extend_from_slice(&[0; 16]);
        let walk = unseamless_core::combat::walk_sync_records(&msg).expect("both lengths walk to the end");
        assert_eq!(walk, vec![0x1234 | ((0x2u64 << 3 | 1) << 32), 0x5678 | ((0x3u64 << 3 | 2) << 32)]);
        let mut long = msg.clone();
        long.push(0);
        assert_eq!(unseamless_core::combat::walk_sync_records(&long), None);
        assert_eq!(unseamless_core::combat::walk_sync_records(&msg[..msg.len() - 16]), None);
    }
}
