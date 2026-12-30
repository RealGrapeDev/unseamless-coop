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
//!
//! The cutscene end (docs/plans/2026-12-05b/01-cutscene-end-black-screen.md; build 20: the guest's Melina scene
//! stopped in its end wait, state 0x401, until Alt+F4). Static, 2.7.2.0 (read-only): the manager's end step
//! `0x140AAC220` asks the world-ready check `0x140622A10(FieldArea)` (one caller, return address `0x140AAC34F`) and
//! sets +0x14C bit 0x400 while it says no. The check needs a main player, FieldArea+0x118 at 0, the area chain
//! `0x140622100` (one caller, return address `0x140622B90`; it also asks the lighting controller's done check
//! `0x140647CF0`) when the player has a hit object, and then the end block's clock and lighting changes (FieldArea
//! +0x180..+0x18C) issued on an earlier frame and done; it then clears the block (+0x180 word 0xFFFF, +0x184 float
//! 0, +0x188 dword 0, +0x18C byte 0) and says yes. The fade-in steps after it (`0x140AAC770`, `0x140AAC6A0`) have no
//! gate of their own. This module:
//! - tracks whether a scene plays or is queued ([`scene_busy`], [`idle_for`]: solo_rules defers world resets on them);
//! - on the host, tells the guests when its own scene ended (progress [`KIND_SCENE_END`], switch `epilog_bound`);
//! - wraps the check and the area chain (switches `epilog_bound` / `epilog_watch`): an end wait that keeps saying no
//!   is closed by the rules of `unseamless_core::cutscene::end_wait_action` with the check's own clear values, and its
//!   inputs are logged (`epilog_watch`);
//! - the fade rescue also out of a session (`fade_rescue_alone`), and a trip home that does not finish is logged.
//!
//! Melina's first meeting (docs/plans/2026-12-05b/05-melina-torrent-probes.md, live switch `melina_watch`, log only).
//! Static, 2.7.2.0 (read-only): the bank-2002 handler `0x140573960(rcx = the bank, r8 = the event, xmm1)` reads the
//! instruction at `[event+0xD0]` (+4 its index, +8 the argument length, +0x10 the argument offset) and the arguments at
//! `[event+0xD8]` (else resolved from `[event+0xC8]` and that offset). By the lobby word (CSSessionManager+0xC): 3
//! (host) runs the bank's play `0x140573C60` and sends 0x68 (`0x140CA39A0`) with {the event's +0x30 id and slot, its
//! +0x38 key, the cutscene id the play returned}; 6 (guest) sets `event+0xE8` and stores ONE wait in the event system
//! `[0x143D6EC60]` (`0x140588A20`: +0xE0 id and slot, +0xE8 key, +0xF0 a copy of the arguments, +0xF8 their length,
//! +0xFC the instruction index; `0x140589040` empties it: +0xF0 0, +0xFC -1); otherwise it plays locally. The guest's
//! consumer `0x14058A4B0` (lobby 6 only, one message a frame, while no cutscene plays) queues the read 0x68s, then
//! finds the running event with the message's id and key: none -> it plays the cutscene id directly (`0x1405F4CD0`,
//! edx 0); found but no wait stored -> the message stays queued (tried again next frame); a stored wait with the same
//! id and key -> the event resumes that instruction and the wait is emptied; another event's wait -> the message is
//! dropped. This module logs each bank-2002 instruction (arguments, lobby) and, on the guest, each 0x68 read with the
//! wait slot at the read and when it next changes (at most 3 s); event 950's messages also log this game's Melina
//! flags (flag_sync.rs).
//!
//! A guest's own rest scene (docs/plans/2026-12-28/07-a-guests-rest-plays-its-own-scene.md, PORT item 192; started by
//! boss_intro.rs). Its finish step `0x140AA81E0` sets +0xBC bit 0x10 on every guest and then waits (`0x140AA8420`) for bit
//! 0x40, the host's end word; `0x140AA7FE0(scene)` sets it (the 0x66 reader's own call). Nobody sends that word for a scene of
//! this player's own, so [`own_scene_frame`] makes that call, whatever the lobby says by then. The same call ends a finish
//! wait of any guest scene older than 10 s (docs/plans/2026-12-28/08, PORT item 193).
//!
//! The one stored scene wait of the event system: [`stored_wait`], [`event_waits`], [`empty_wait`] (rest_lock.rs).

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use eldenring::cs::{CSFade, CSSessionManager, LobbyState, WorldChrMan};
use fromsoftware_shared::Subclass;
use ilhook::x64::{CallbackOption, HookFlags, Registers};
use unseamless_core::cutscene::{self, Chain, EndWait, HoldClass, Role, Rule, Session};
use unseamless_core::own_scene;

use crate::door_watch::{Known, take_line};

const BLACK_LIMIT: Duration = Duration::from_secs(10);
const RESCUE_EVERY: Duration = Duration::from_secs(30);
const LOG_MAX: u32 = 300;

pub(crate) const REMO_OFFSET: usize = 0x1_43d7_5ae8 - 0x1_4000_0000;
const PLAY_OFFSET: usize = 0x1_405f_4cd0 - 0x1_4000_0000;
const PLAY_PROLOGUE: [u8; 11] = [0x40, 0x53, 0x56, 0x57, 0x48, 0x81, 0xEC, 0xC0, 0x04, 0x00, 0x00];
pub(crate) const CUTSCENE_SEND_OFFSET: usize = 0x1_40ca_39a0 - 0x1_4000_0000;
const CUTSCENE_SEND_PROLOGUE: [u8; 15] = [0x48, 0x89, 0x5C, 0x24, 0x08, 0x48, 0x89, 0x74, 0x24, 0x10, 0x57, 0x48, 0x83, 0xEC, 0x30];
// Build 25 (docs/plans/2026-12-08/04, one hook per site): the skip request `0x140A9E5D0` and the EMEVD bank-2002
// handler `0x140573960` are hooked by boss_intro.rs (`Retn` hooks), which runs this module's lines ([`log_skip`],
// [`log_event_instruction`]) from them. A site boss_intro did not take (`intro_by_walker` off in the switch file at
// start, or its hook failed) gets build 24's log-only hook here, with boss_intro's byte guards (the skip's covers the
// whole moved run, 18 bytes; build 24 checked 13).
/// The event system singleton's slot (`[0x143D6EC60]`): its +0xE0..+0x100 hold the guest's one stored cutscene wait.
pub(crate) const CUTSCENE_WAIT_SYSTEM_OFFSET: usize = 0x1_43d6_ec60 - 0x1_4000_0000;
/// Empties that wait `(event system)`.
const EMPTY_WAIT_OFFSET: usize = 0x1_4058_9040 - 0x1_4000_0000;
const EMPTY_WAIT_PROLOGUE: [u8; 13] = [0x40, 0x53, 0x48, 0x83, 0xEC, 0x40, 0x48, 0x8B, 0x91, 0xF0, 0x00, 0x00, 0x00];
/// Takes the first message off the 0x68 queue `(event system + 0x100)`: its list at +8, its count at +0x10; a node holds the
/// message at +0x10 (event, slot, key, cutscene).
const POP_QUEUED_OFFSET: usize = 0x1_4058_ba90 - 0x1_4000_0000;
const POP_QUEUED_PROLOGUE: [u8; 24] = [
    0x48, 0x8B, 0x41, 0x08, 0x48, 0x8B, 0x10, 0x4C, 0x8B, 0x42, 0x08, 0x48, 0x8B, 0x02, 0x49, 0x89, 0x00, 0x48, 0x8B, 0x42, 0x08, 0x4C, 0x8B, 0x02,
];
/// Marks a scene's finish wait as over `(scene)`: the whole function (+0xBC: with 0x10, sets 0x40).
const END_WORD_OFFSET: usize = 0x1_40aa_7fe0 - 0x1_4000_0000;
const END_WORD_PROLOGUE: [u8; 24] = [
    0x8B, 0x81, 0xBC, 0x00, 0x00, 0x00, 0xA8, 0x10, 0x74, 0x0D, 0xA8, 0x40, 0x75, 0x09, 0x83, 0xC8, 0x40, 0x89, 0x81, 0xBC, 0x00, 0x00, 0x00, 0xC3,
];
/// Melina's first meeting (common event 950).
const MELINA_EVENT: u32 = 950;
/// Event 950's cutscenes: 6042000N, one per grace (build 20's dump: 2002[3] 60420000 + the grace's group).
const MELINA_CUTSCENES: std::ops::RangeInclusive<i32> = 60_420_000..=60_420_007;
/// Bank-2002 instruction lines and 0x68 read lines per game (each with one cap line).
const EVENT_INS_LOG_MAX: u32 = 100;
static EVENT_INS_LOGS: AtomicU32 = AtomicU32::new(0);
const WAIT_READ_LOG_MAX: u32 = 100;
static WAIT_READ_LOGS: AtomicU32 = AtomicU32::new(0);
/// A 0x68 read's line is written when the wait slot changes, or after this long.
const WAIT_READ_SETTLE: Duration = Duration::from_secs(3);
/// 0x68 reads waiting for their line (at most this many; more are written at once).
const WAIT_READS_MAX: usize = 8;

/// The guest's stored cutscene wait (the event system's +0xE0..+0x100).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct WaitSlot {
    event: u32,
    slot: u32,
    key: u32,
    args: u64,
    len: u32,
    ins: u32,
}

/// A 0x68 this game read: the message (event id, key, cutscene id) and the wait slot at the read.
#[derive(Clone, Copy, Debug, PartialEq)]
struct WaitRead {
    event: u32,
    key: u32,
    cutscene: i32,
    before: Option<WaitSlot>,
    /// An event with this id and key runs here and waits for a scene.
    waits: bool,
    at: Instant,
}

static WAIT_READS: Mutex<Vec<WaitRead>> = Mutex::new(Vec::new());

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
    // The game's bytes, read through every hook and patch this mod placed (spec 07, PORT item 149).
    crate::patch::code_matches(site, expected)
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
    // melina_watch: the play's rcx block starts with the cutscene id (its callers: the bank's play, the guest's direct
    // play of a 0x68 for no running event). One of event 950's scenes logs this game's Melina flags at the play too (a
    // flag may change between a guest's 0x68 read and its play); flag_sync writes one line per message.
    if crate::solo_rules::live_melina_watch() && r.rcx >= 0x10000 && r.rcx.is_multiple_of(4) {
        let cutscene = peek::<i32>(r.rcx as usize);
        if MELINA_CUTSCENES.contains(&cutscene) {
            crate::flag_sync::melina_flags_line("the play request");
        }
    }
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
    if peek::<u32>(p) == MELINA_EVENT {
        crate::flag_sync::melina_flags_line("the host's 0x68 send");
    }
}

/// The bank-2002 instruction line (pure). The first three argument words are the cutscene id, its method and its target
/// (the player entity) in every cutscene instruction event 950 runs (build 20's dump: 2002[3] 60420000 / 16 / 10000;
/// the bank's play `0x140573C60` reads the first two words in every case, the third as an entity in the targeted ones).
fn event_instruction_text(event: u32, slot: u32, key: u32, op: u32, len: u64, args: Option<&[u8]>, lobby: Option<LobbyState>) -> String {
    let hex = args.map(|a| a.iter().map(|b| format!("{b:02x}")).collect::<String>()).unwrap_or_else(|| "(not read)".to_string());
    let word = |a: &[u8], at: usize| u32::from_le_bytes([a[at], a[at + 1], a[at + 2], a[at + 3]]);
    let named = match args {
        Some(a) if a.len() >= 8 => {
            let target = if a.len() >= 12 { format!(", target {}", word(a, 8)) } else { String::new() };
            format!(", cutscene {} method {}{target}", word(a, 0) as i32, word(a, 4))
        }
        _ => String::new(),
    };
    format!(
        "cutscene: event instruction (bank 2002) in event {event}: args {hex} (lobby {lobby:?}; 2002[{op}], {len} argument bytes{named}; event slot {slot} key {key:#x})"
    )
}

/// The argument bytes shown for one instruction.
const EVENT_ARGS_SHOWN: usize = 32;

/// Whether an instruction's arguments lie inside its script file's argument data (pure): `offset` and `len` are the
/// instruction's (+0x10, +8), `section` the file's argument data length (its header +0x70, the public EMEVD layout; the
/// game's own resolver `0x140CE3A30` reads the data's offset at +0x78 beside it).
fn args_in_file(offset: u64, len: usize, section: u64) -> bool {
    offset.checked_add(len as u64).is_some_and(|end| len > 0 && end <= section)
}

/// The arguments of the instruction an event is running (`[event+0xD8]`, else its script data plus the instruction's
/// offset, as the handler resolves them), and up to [`EVENT_ARGS_SHOWN`] of their bytes. No OS memory question on the
/// script path: the handler itself reads `[event+0xC8]+8` and that data's `+0x78` on every path (static reading of
/// `0x140573960` and `0x140CE3A30`), and the bytes are read only inside the file's argument data. A substituted copy at
/// `[event+0xD8]` is read when the last second's memory answers hold it, else after at most one question.
pub(crate) fn instruction_args(event: usize, ins: usize) -> Option<Vec<u8>> {
    let len = (peek::<u64>(ins + 8) as usize).min(EVENT_ARGS_SHOWN);
    if len == 0 {
        return None;
    }
    let copy = peek::<usize>(event + 0xd8);
    let at = if copy >= 0x10000 {
        if !crate::door_watch::readable_cached(copy, len) && !crate::door_watch::readable(copy, len) {
            return None;
        }
        copy
    } else {
        // The handler's own null checks: the context is dereferenced as it is, its data checked for null.
        let ctx = peek::<usize>(event + 0xc8);
        if ctx < 0x10000 {
            return None;
        }
        let data = peek::<usize>(ctx + 8);
        if data < 0x10000 {
            return None;
        }
        let (section, first, offset) = (peek::<u64>(data + 0x70), peek::<u64>(data + 0x78), peek::<u64>(ins + 0x10));
        if first == u64::MAX || !args_in_file(offset, len, section) {
            return None;
        }
        data.wrapping_add(first as usize).wrapping_add(offset as usize)
    };
    Some((0..len).map(|k| peek::<u8>(at + k)).collect())
}

/// The bank-2002 handler's entry (melina_watch, log only; registers untouched). The event (r8) and its instruction
/// (`[event+0xD0]`) are read by the handler itself right after this hook (`[r8+0xD8]`, `[r8+0xD0]`, the instruction's
/// +4 and +0x10, the event's +0x30 and +0x38), so they are read here without an OS memory question.
pub(crate) fn log_event_instruction(regs: *mut Registers) {
    if !crate::solo_rules::live_melina_watch() || !crate::door_watch::cap_open(&EVENT_INS_LOGS, EVENT_INS_LOG_MAX) {
        return;
    }
    // SAFETY: ilhook's saved registers (read only): r8 = the event running the instruction.
    let event = unsafe { (*regs).r8 as usize };
    if event < 0x10000 || !event.is_multiple_of(8) {
        return;
    }
    let (id, slot, key) = (peek::<u32>(event + 0x30), peek::<u32>(event + 0x34), peek::<u32>(event + 0x38));
    let ins = peek::<usize>(event + 0xd0);
    if ins < 0x10000 || !ins.is_multiple_of(4) {
        return;
    }
    let args = instruction_args(event, ins);
    let text = event_instruction_text(id, slot, key, peek::<u32>(ins + 4), peek::<u64>(ins + 8), args.as_deref(), lobby());
    if take_line(&EVENT_INS_LOGS, EVENT_INS_LOG_MAX, "cutscene: event instructions (bank 2002)") {
        log::info!("{text}");
    }
    if id == MELINA_EVENT {
        crate::flag_sync::melina_flags_line("event 950's cutscene instruction (bank 2002)");
    }
}

/// The event system's stored cutscene wait, if the system exists.
fn read_wait_slot() -> Option<WaitSlot> {
    let sys = peek::<usize>(BASE.load(Ordering::Relaxed) + CUTSCENE_WAIT_SYSTEM_OFFSET);
    (sys >= 0x10000).then(|| WaitSlot {
        event: peek::<u32>(sys + 0xe0),
        slot: peek::<u32>(sys + 0xe4),
        key: peek::<u32>(sys + 0xe8),
        args: peek::<u64>(sys + 0xf0),
        len: peek::<u32>(sys + 0xf8),
        ins: peek::<u32>(sys + 0xfc),
    })
}

/// The event system object.
pub(crate) fn event_system() -> Option<usize> {
    let base = BASE.load(Ordering::Relaxed);
    let sys = if base == 0 { 0 } else { peek::<usize>(base + CUTSCENE_WAIT_SYSTEM_OFFSET) };
    (sys >= 0x10000).then_some(sys)
}

/// An event instance looked up by its id and key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Running {
    At(usize),
    No,
    /// The lists could not be walked to their end.
    Unknown,
}

/// The running event lists are walked at most this far.
const EVENTS_MAX: usize = 8192;

/// The running event with this id and key: the 0x68 reader's own walk (the event system's lists at +0 and +8, linked through
/// +0x28; an event that ended is not in them).
pub(crate) fn find_running(id: u32, key: u32) -> Running {
    let Some(sys) = event_system() else { return Running::Unknown };
    for head in [sys, sys + 8] {
        let mut node = peek::<usize>(head);
        let mut n = 0;
        while node != 0 {
            if node < 0x10000 || !node.is_multiple_of(8) || n >= EVENTS_MAX {
                return Running::Unknown;
            }
            if peek::<u32>(node + 0x30) == id && peek::<u32>(node + 0x38) == key {
                return Running::At(node);
            }
            node = peek::<usize>(node + 0x28);
            n += 1;
        }
    }
    Running::No
}

/// Whether the event with this id and key runs and waits for a scene (its byte +0xE8: set by the scene handler, cleared when
/// the wait passes; a restarted instance has it clear). None: not known.
pub(crate) fn event_waits(id: u32, key: u32) -> Option<bool> {
    match find_running(id, key) {
        Running::At(event) => Some(peek::<u8>(event + 0xe8) != 0),
        Running::No => Some(false),
        Running::Unknown => None,
    }
}

/// The event (id, key) the stored scene wait names, when one is stored.
pub(crate) fn stored_wait() -> Option<(u32, u32)> {
    read_wait_slot().filter(slot_waiting).map(|s| (s.event, s.key))
}

/// Empty the stored scene wait with the game's own function (game thread). False: its code differs, or no event system.
pub(crate) fn empty_wait() -> bool {
    let base = BASE.load(Ordering::Relaxed);
    let Some(sys) = event_system() else { return false };
    if !code_reads(base + EMPTY_WAIT_OFFSET, &EMPTY_WAIT_PROLOGUE) {
        return false;
    }
    // SAFETY: the byte-checked function that frees the slot's argument copy and marks it empty (its other callers: the store of
    // a new wait and the 0x68 reader), with the live event system, on the game thread.
    unsafe { std::mem::transmute::<usize, extern "win64" fn(usize)>(base + EMPTY_WAIT_OFFSET)(sys) };
    true
}

/// Whether a wait is stored (pure): the consumer's own test is the argument copy at +0xF0.
fn slot_waiting(s: &WaitSlot) -> bool {
    s.args != 0
}

fn slot_text(s: Option<WaitSlot>) -> String {
    match s {
        None => "unreadable".to_string(),
        Some(s) if !slot_waiting(&s) => format!("empty (event {} key {:#x} instruction {:#x})", s.event, s.key, s.ins),
        Some(s) => format!("event {} slot {} key {:#x} instruction 2002[{}] ({} argument bytes)", s.event, s.slot, s.key, s.ins, s.len),
    }
}

/// What the guest's consumer does with a 0x68 for (event, key) given the wait slot at the read and whether that event waits
/// (pure; static reading of `0x14058A4B0`, see the module notes).
fn read_outcome(slot: Option<WaitSlot>, event: u32, key: u32, waits: bool) -> &'static str {
    match slot {
        None => "the event system was not readable",
        Some(s) if !slot_waiting(&s) => {
            "no wait stored: queued while an event with this id and key runs (until it waits), else the cutscene plays directly"
        }
        Some(s) if s.event == event && s.key == key && waits => "the stored wait matches: the waiting event resumes",
        Some(s) if s.event == event && s.key == key => "the stored wait names this event, which waits no more: the scene plays, no event resumes",
        Some(_) => "another event's wait is stored: dropped if an event with this id and key runs, else the cutscene plays directly",
    }
}

/// Whether a 0x68 read's line is written now (pure): the slot changed since the read, or [`WAIT_READ_SETTLE`] passed.
fn read_settled(before: Option<WaitSlot>, now: Option<WaitSlot>, elapsed: Duration) -> bool {
    before != now || elapsed >= WAIT_READ_SETTLE
}

/// The 0x68 read line (pure).
fn wait_read_text(read: &WaitRead, after: Option<WaitSlot>, elapsed: Duration) -> String {
    let waiting = if read.before.is_some_and(|s| slot_waiting(&s)) { "yes" } else { "no" };
    format!(
        "cutscene: 0x68 read: event {} key {:#x} cutscene {}: wait slot {} -> {} ({} ms later), a waiting event {waiting} at the read; {}",
        read.event,
        read.key,
        read.cutscene,
        slot_text(read.before),
        slot_text(after),
        elapsed.as_millis(),
        read_outcome(read.before, read.event, read.key, read.waits)
    )
}

/// From net_trace's per-member read (melina_watch): this game read a 0x68 (`readable` bytes at `data`).
pub(crate) fn on_cutscene_read(data: usize, readable: u32) {
    if !crate::solo_rules::live_melina_watch() || readable < 16 || data < 0x10000 {
        return;
    }
    let (event, key) = (peek::<u32>(data), peek::<u32>(data + 8));
    let read = WaitRead {
        event,
        key,
        cutscene: peek::<i32>(data + 0xc),
        before: read_wait_slot(),
        waits: event_waits(event, key) == Some(true),
        at: Instant::now(),
    };
    if read.event == MELINA_EVENT {
        crate::flag_sync::melina_flags_line("the guest's 0x68 read");
        // The frame tick writes the 950 read line (decision 4; game reads stay on the game thread).
        MELINA_READ.store(true, Ordering::Relaxed);
    }
    if !crate::door_watch::cap_open(&WAIT_READ_LOGS, WAIT_READ_LOG_MAX) {
        return;
    }
    let full = match WAIT_READS.try_lock() {
        Ok(mut list) if list.len() < WAIT_READS_MAX => {
            list.push(read);
            false
        }
        _ => true,
    };
    if full && take_line(&WAIT_READ_LOGS, WAIT_READ_LOG_MAX, "cutscene: 0x68 reads") {
        log::info!("{}", wait_read_text(&read, read.before, Duration::ZERO));
    }
}

/// Every frame (melina_watch): the 0x68 reads whose wait slot changed or that waited [`WAIT_READ_SETTLE`].
fn wait_reads_frame() {
    let Ok(mut list) = WAIT_READS.try_lock() else { return };
    if list.is_empty() {
        return;
    }
    let now_slot = read_wait_slot();
    let now = Instant::now();
    let mut due = Vec::new();
    list.retain(|r| {
        let elapsed = now.saturating_duration_since(r.at);
        let settled = read_settled(r.before, now_slot, elapsed);
        if settled {
            due.push((*r, elapsed));
        }
        !settled
    });
    drop(list);
    for (read, elapsed) in due {
        if take_line(&WAIT_READ_LOGS, WAIT_READ_LOG_MAX, "cutscene: 0x68 reads") {
            log::info!("{}", wait_read_text(&read, now_slot, elapsed));
        }
    }
}

/// The return address (rva) of the skip's call in InGameStep's update `0x140AFBEB0`, the map exit's state 8 (static,
/// read-only: the skip `0x140A9E5D0` has two direct callers, this one and `0x1408BDB80`; build 20's three "skip
/// requested" lines each came right after "map exit state 7 ... (now 8)").
const MAP_EXIT_SKIP_RETURN: usize = 0x1_40af_ce38 - 0x1_4000_0000;

pub(crate) fn log_skip(regs: *mut Registers) {
    // SAFETY: ilhook's saved registers of this call (read only); rsp is the entry's, so [rsp] is the return address.
    let rsp = unsafe { (*regs).rsp } as usize;
    let base = BASE.load(Ordering::Relaxed);
    let caller = if rsp != 0 && base != 0 { peek::<usize>(rsp).wrapping_sub(base) } else { 0 };
    log_limited(format_args!("{}", skip_text(caller, lobby())));
}

/// Whether a skip call (its entry `rsp`) comes from the game's map exit, not a player (boss_intro's walker press).
pub(crate) fn skip_is_map_exit(rsp: usize) -> bool {
    let base = BASE.load(Ordering::Relaxed);
    rsp != 0 && base != 0 && peek::<usize>(rsp).wrapping_sub(base) == MAP_EXIT_SKIP_RETURN
}

/// Whether the 0x68 send's entry reads as expected (boss_intro's own send; read before this module's log hook on it).
pub(crate) fn send_reads_as_expected(base: usize) -> bool {
    code_reads(base + CUTSCENE_SEND_OFFSET, &CUTSCENE_SEND_PROLOGUE)
}

/// The skip line (pure; spec 2026-12-05b/06 item 7): its caller, and whether that is the game's map exit.
fn skip_text(caller: usize, lobby: Option<LobbyState>) -> String {
    if caller == MAP_EXIT_SKIP_RETURN {
        format!("skip requested (caller rva {caller:#x}: the game's map exit, not a player; lobby {lobby:?})")
    } else {
        format!("skip requested (caller rva {caller:#x}; lobby {lobby:?}; in a session only the host's skip counts)")
    }
}

/// A log-only hook: (name, site, expected entry bytes, body).
type LogHook = (&'static str, usize, &'static [u8], fn(*mut Registers));

pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    let end_word = code_reads(base + END_WORD_OFFSET, &END_WORD_PROLOGUE);
    END_WORD_OK.store(end_word, Ordering::Relaxed);
    if !end_word {
        log::warn!("cutscene_watch: the scene's end word does not read as expected; a guest's rest scene stays the host's, a finish wait is not released");
    }
    install_end_wait(base);
    // The skip request and the bank-2002 handler: boss_intro.rs's hooks (build 25), which call this module's lines; a
    // site it did not take gets build 24's log-only hook (spec 2026-12-08/04 review fix: switch off = build 24's path).
    // melina_watch off in the switch file at start: the event instruction hook is not installed (build 20's code path).
    let event_hook = !crate::solo_rules::melina_watch_off_at_start();
    let skip_site = base + crate::boss_intro::SKIP_PRESS_OFFSET;
    let event_site = base + crate::boss_intro::CUTSCENE_EVENT_OFFSET;
    let hooks: [LogHook; 4] = [
        ("cutscene play", base + PLAY_OFFSET, &PLAY_PROLOGUE, log_play),
        ("cutscene send (0x68)", base + CUTSCENE_SEND_OFFSET, &CUTSCENE_SEND_PROLOGUE, log_send),
        ("cutscene skip request", skip_site, &crate::boss_intro::SKIP_PRESS_PROLOGUE, log_skip),
        // Build 21 (live switch `melina_watch`): each cutscene instruction's arguments (log only).
        ("cutscene event instruction (bank 2002)", event_site, &crate::boss_intro::CUTSCENE_EVENT_PROLOGUE, log_event_instruction),
    ];
    for (name, site, bytes, body) in hooks {
        if (site == skip_site && crate::boss_intro::skip_taken()) || (site == event_site && crate::boss_intro::handler_taken()) {
            continue;
        }
        if site == event_site && !event_hook {
            log::info!("cutscene_watch: {name} not hooked (live switch melina_watch is off in the switch file at start)");
            continue;
        }
        if !code_reads(site, bytes) {
            log::warn!("cutscene_watch: {name} at {site:#x} does not read as expected; not hooked");
            continue;
        }
        // SAFETY: a byte-checked function entry (ilhook relocates a rip-relative load among the moved bytes: the
        // event instruction hook's); the callback only reads registers and logs.
        let hook = unsafe {
            crate::hook::place_jmp_back(
                name,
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
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // A closed end wait's message, queued by the hook (never shown from inside the game's cutscene step).
        if RELEASE_MESSAGE.swap(false, Ordering::Relaxed) {
            crate::coop_messages::show("The cutscene did not end on this game; it was closed.");
        }
        // R5's message, queued by the frame's close (docs/plans/2026-12-09b/06).
        if R5_MESSAGE.swap(false, Ordering::Relaxed) {
            crate::coop_messages::show("The scene was skipped to keep you connected.");
        }
    }));
    let _ = catch_unwind(AssertUnwindSafe(watch));
}

fn watch() {
    // Whatever the switches say: solo_rules' deferred resets and the end wait read this.
    let view = manager_view();
    let busy = busy_of(view);
    track_scene(busy, view.map(|(bits, _)| bits));
    // docs/plans/2026-12-09b/06: R5 (a guest's scene stalled in its start), the busy word and the host's pause, the
    // 950 read line (each under its own switch).
    let bits = view.map(|(bits, _)| bits);
    own_scene_frame(bits);
    shown_frame(bits);
    drop_queued_second();
    start_stall_frame(bits);
    let playing = bits.is_some_and(|b| b & 1 != 0);
    let _ = catch_unwind(AssertUnwindSafe(|| crate::scene_drain::frame(playing, own_scene_playing().is_some())));
    busy_pause_frame(busy);
    if crate::solo_rules::live_melina_watch() {
        melina_read_line();
    }
    // The guest's 0x68 reads and their wait slot (live switch `melina_watch`, log only).
    if crate::solo_rules::live_melina_watch() {
        wait_reads_frame();
    }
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
    // Spec 2026-12-05b/01 F3 (`fade_rescue_alone`): out of a session too (build 20: the guest's game going home sat
    // black for 150 s), with the load and the map exit named instead of the session's protocol.
    // Review 2026-12-05: in a session the protocol-6 test stays (a join's wait has no load and no map exit).
    let calm = if crate::solo_rules::live_fade_rescue_alone() {
        let in_lobby = matches!(LOBBY_NOW.load(Ordering::Relaxed), LOBBY_HOST | LOBBY_CLIENT);
        rescue_calm(
            in_lobby,
            in_lobby && in_session_ingame(),
            player_active(),
            crate::join_speed::in_load(),
            crate::join_speed::map_exit_state(),
            busy,
        )
    } else {
        in_session_ingame() && player_active() && !bits.is_some_and(|b| b & 1 != 0)
    };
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

// ---- the cutscene end (docs/plans/2026-12-05b/01-cutscene-end-black-screen.md) ------------------------------------

/// `Progress` kind: the host's own cutscene went from playing to idle (`id` 0, `who` empty). Sent on that edge while
/// the lobby is Host and the switch `epilog_bound` is on; a guest takes it as the host's scene end (R1). 29 is taken
/// (flag_sync's grace off) and 32 is the last kind in use; 33 is the next free one.
pub const KIND_SCENE_END: u8 = 33;

/// The world-ready check of the cutscene manager's end step (FieldArea in rcx; returns al).
const EPILOG_READY_OFFSET: usize = 0x1_4062_2a10 - 0x1_4000_0000;
/// Its first four instructions (push rbp; push rsi; push rdi; sub rsp,40h; mov qword [rsp+20h],-2): the 17 bytes the
/// hook moves, no relative operand.
const EPILOG_READY_PROLOGUE: [u8; 17] =
    [0x40, 0x55, 0x56, 0x57, 0x48, 0x83, 0xEC, 0x40, 0x48, 0xC7, 0x44, 0x24, 0x20, 0xFE, 0xFF, 0xFF, 0xFF];
/// The return address of its one call, in the end step `0x140AAC220`.
const EPILOG_READY_RETURN: usize = 0x1_40aa_c34f - 0x1_4000_0000;
/// The area chain (FieldArea, an area object; returns al).
const AREA_CHAIN_OFFSET: usize = 0x1_4062_2100 - 0x1_4000_0000;
/// Its first four instructions (push rdi; mov eax,1ED0h; the stack probe call; sub rsp,rax): the 15 bytes the hook
/// moves (the probe call is relocated by the hook library).
const AREA_CHAIN_PROLOGUE: [u8; 15] = [0x40, 0x57, 0xB8, 0xD0, 0x1E, 0x00, 0x00, 0xE8, 0x44, 0xD4, 0xED, 0x01, 0x48, 0x2B, 0xE0];
/// The return address of its one call, inside the world-ready check.
const AREA_CHAIN_RETURN: usize = 0x1_4062_2b90 - 0x1_4000_0000;
/// The statics the end wait's probe reads (data, read only): WorldChrMan, WorldAreaTime (the clock's done check
/// `0x1406442A0` is called with it), the graphics root (`[[[it]+0x10]+0x720]+0x30` is that check's byte) and the
/// lighting controller (its done check `0x140647CF0`).
const EPILOG_CHR_MAN_OFFSET: usize = 0x1_43d6_d018 - 0x1_4000_0000;
const EPILOG_AREA_TIME_OFFSET: usize = 0x1_43d7_0388 - 0x1_4000_0000;
const EPILOG_GRAPHICS_OFFSET: usize = 0x1_43d8_2150 - 0x1_4000_0000;
const EPILOG_LIGHTING_OFFSET: usize = 0x1_43d7_0410 - 0x1_4000_0000;

/// An end wait held this long gets probe lines and an end summary.
const PROBE_AFTER: Duration = Duration::from_millis(500);
const PROBE_EVERY: Duration = Duration::from_secs(1);
const PROBE_PER_SCENE: u32 = 60;
const PROBE_LINES_MAX: u32 = 600;
const SUMMARY_LINES_MAX: u32 = 600;
const HOST_END_LINES_MAX: u32 = 100;
/// The trip-home watch: a map exit out of a session not finished after this long, one line per this long.
const TRIP_AFTER: Duration = Duration::from_secs(10);
const TRIP_LINES_MAX: u32 = 30;

/// The area chain's answer inside the current call of the world-ready check: 0 fail, 1 pass, 2 not run.
const AREA_NOT_RUN: u8 = 2;
/// The area chain is not hooked (its bytes differ or the hook failed): its answer is unknown, the end wait only logged.
const AREA_UNHOOKED: u8 = 3;
static AREA_RESULT: AtomicU8 = AtomicU8::new(AREA_NOT_RUN);
/// Whether the area chain's wrapper is installed: without its answer a pending hold cannot be told apart, so no end wait
/// is closed (review 2026-12-05; the check's own wrapper still logs).
static CHAIN_HOOKED: AtomicBool = AtomicBool::new(false);
/// The scene (a [`SCENE_SEQ`] value) the mod closed an end wait in (`u32::MAX`: none): at most one release per scene.
static RELEASED_SCENE: AtomicU32 = AtomicU32::new(u32::MAX);
/// Cutscenes this game played since start: bumped each time +0x14C bit 0 turns on ([`play_step`]), not on the busy
/// edge. Review 2026-12-05b: a queued scene keeps [`scene_busy`] on between the Scion's chained cutscenes, so a busy
/// count made them one scene, and after the first one's release the second's end wait was never bounded (R1-R4 off).
static SCENE_SEQ: AtomicU32 = AtomicU32::new(0);
static RELEASE_MESSAGE: AtomicBool = AtomicBool::new(false);
/// This game's lobby as the last frame read it, for code that may run off the game thread.
static LOBBY_NOW: AtomicU8 = AtomicU8::new(LOBBY_UNKNOWN);
const LOBBY_UNKNOWN: u8 = 0;
const LOBBY_HOST: u8 = 1;
const LOBBY_CLIENT: u8 = 2;
const LOBBY_OTHER: u8 = 3;
/// The cutscene manager's +0x14C as the last frame read it (`u32::MAX`: unknown).
static BITS_NOW: AtomicU32 = AtomicU32::new(u32::MAX);
static PROBE_LINES: AtomicU32 = AtomicU32::new(0);
static SUMMARY_LINES: AtomicU32 = AtomicU32::new(0);
static HOST_END_LINES: AtomicU32 = AtomicU32::new(0);
static TRIP_LINES: AtomicU32 = AtomicU32::new(0);
/// When the host's scene-end word last arrived (a guest).
static HOST_END_WORD: Mutex<Option<Instant>> = Mutex::new(None);

/// This game's scenes, as the frame tick sees them.
struct SceneTrack {
    busy: bool,
    /// When the last scene went idle (None: one plays, or none since start).
    idle_since: Option<Instant>,
    /// When the current (or last) busy stretch began, and whether this game was in a session then.
    started: Option<Instant>,
    in_session_at_start: bool,
    /// Whether a cutscene plays (+0x14C bit 0, the last known read), and when the current (or last) one began.
    playing: bool,
    play_started: Option<Instant>,
    /// The trip-home watch: since when a map exit runs out of a session, and the last line.
    exit_since: Option<Instant>,
    exit_line: Option<Instant>,
}
static SCENE: Mutex<SceneTrack> = Mutex::new(SceneTrack {
    busy: false,
    idle_since: None,
    started: None,
    in_session_at_start: false,
    playing: false,
    play_started: None,
    exit_since: None,
    exit_line: None,
});

/// One end wait (the world-ready check said no at the end step).
struct Hold {
    scene: u32,
    since: Instant,
    /// It passed, or the mod closed it: a later "no" starts a new hold.
    closed: bool,
    /// A session was seen while it held.
    saw_session: bool,
    /// The "would close" line was written (switch `epilog_bound` off).
    would_said: bool,
    /// The class of the last "no" (for the end summary; review 2026-12-05).
    class: HoldClass,
    probe_last: Option<Probe>,
    probe_at: Option<Instant>,
    /// Probe lines written in this hold's scene: a later hold in the same scene carries it on (60 a scene, not a hold).
    probe_lines: u32,
}
static HOLD: Mutex<Option<Hold>> = Mutex::new(None);

/// The pointers behind the probe: WorldChrMan, WorldAreaTime, the graphics root's two links and its byte's node, the
/// lighting controller. Review 2026-12-05: each is checked once per pointer (key 0, like [`MANAGER_KNOWN`]), not once
/// per load: the probe runs inside the game's cutscene step, an OS question costs 6 to 17 ms in this game, and every
/// link is one the game's own end-wait checks follow from its statics.
static PROBE_KNOWN: Mutex<Known<6>> = Mutex::new(Known::new());
/// The key [`PROBE_KNOWN`] is checked with (never changes: once per pointer).
const PROBE_KEY: u32 = 0;
/// The CSRemo object and its cutscene manager: long-lived, so each is checked once per pointer (not per load: the
/// frame tick reads them every frame and an OS question costs 6 to 17 ms in this game).
static MANAGER_KNOWN: Mutex<Known<2>> = Mutex::new(Known::new());

/// The cutscene manager's state bits (+0x14C) and queue count (+0xB8), its pointers checked readable (None: unknown).
fn manager_view() -> Option<(u32, u64)> {
    let base = BASE.load(Ordering::Relaxed);
    if base == 0 {
        return None;
    }
    let mut known = MANAGER_KNOWN.try_lock().ok()?;
    // The static is in the image (always mapped); the CSRemo object and the manager are checked.
    let remo = peek::<usize>(base + REMO_OFFSET);
    if !known.check(0, remo, 0x10, 0, crate::door_watch::readable) {
        return None;
    }
    let man = peek::<usize>(remo + 8);
    known.check(1, man, 0x150, 0, crate::door_watch::readable).then(|| (peek::<u32>(man + 0x14c), peek::<u64>(man + 0xb8)))
}

/// Busy from the manager's view (pure): a scene plays (bit 0) or one is queued.
fn busy_of(view: Option<(u32, u64)>) -> bool {
    view.is_some_and(|(bits, queued)| bits & 1 != 0 || queued != 0)
}

/// Whether this game's cutscene plays (+0x14C bit 0) or one is queued (the manager's queue count at +0xB8, which the
/// map exit's idle test `0x140A9E560` also reads). Unknown reads as not busy.
pub fn scene_busy() -> bool {
    busy_of(manager_view())
}

/// How long [`scene_busy`] has read false without a break (0 while busy; `Duration::MAX` when no scene was seen since
/// start). Updated by the frame tick.
pub fn idle_for() -> Duration {
    let Ok(s) = SCENE.try_lock() else { return Duration::ZERO };
    idle_from(s.busy, s.idle_since, Instant::now())
}

/// [`idle_for`] from its parts (pure).
fn idle_from(busy: bool, idle_since: Option<Instant>, now: Instant) -> Duration {
    match (busy, idle_since) {
        (true, _) => Duration::ZERO,
        (false, Some(t)) => now.saturating_duration_since(t),
        (false, None) => Duration::MAX,
    }
}

fn lobby_code(l: Option<LobbyState>) -> u8 {
    match l {
        Some(LobbyState::Host) => LOBBY_HOST,
        Some(LobbyState::Client) => LOBBY_CLIENT,
        Some(_) => LOBBY_OTHER,
        None => LOBBY_UNKNOWN,
    }
}

/// The role and the session state for the end wait (pure): in a session when the lobby is Host or Client; otherwise
/// "left" when this scene began in one or one was seen while it held, else "never".
fn role_and_session(lobby: u8, at_start: bool, saw_session: bool) -> (Role, Session) {
    match lobby {
        LOBBY_HOST => (Role::Host, Session::In),
        LOBBY_CLIENT => (Role::Client, Session::In),
        _ if at_start || saw_session => (Role::Alone, Session::Left),
        _ => (Role::Alone, Session::Never),
    }
}

/// The lobby as the last frame read it, for a log line written off the game thread.
pub(crate) fn lobby_text() -> &'static str {
    match LOBBY_NOW.load(Ordering::Relaxed) {
        LOBBY_HOST => "Host",
        LOBBY_CLIENT => "Client",
        LOBBY_OTHER => "not in a session",
        _ => "unknown",
    }
}

/// Whether this game's cutscene played as the last frame tick read it (bit 0 of the manager's +0x14C; unknown reads as
/// not playing). No read of its own (net_watch's slow-frame count, every frame).
pub(crate) fn playing_cached() -> bool {
    let bits = BITS_NOW.load(Ordering::Relaxed);
    bits != u32::MAX && bits & 1 != 0
}

/// Whether this game's cutscene played as the last frame tick read it, None when the manager was not readable then
/// (boss_start's host-ready check, where unknown is not quiet; [`playing`] reads unknown as not playing).
pub(crate) fn playing_known() -> Option<bool> {
    let bits = BITS_NOW.load(Ordering::Relaxed);
    (bits != u32::MAX).then_some(bits & 1 != 0)
}

/// The cutscene manager's state as the last frame read it, for a line written off the game thread.
pub(crate) fn state_text_cached() -> String {
    match BITS_NOW.load(Ordering::Relaxed) {
        u32::MAX => "unknown".to_string(),
        b if b & 1 != 0 => format!("playing ({b:#x})"),
        b => format!("idle ({b:#x})"),
    }
}

/// The frame tick's part: scene edges, the host's scene-end word, the hold's end, the trip-home watch.
fn track_scene(busy: bool, bits: Option<u32>) {
    let now = Instant::now();
    let code = lobby_code(lobby());
    LOBBY_NOW.store(code, Ordering::Relaxed);
    BITS_NOW.store(bits.unwrap_or(u32::MAX), Ordering::Relaxed);
    let in_session = matches!(code, LOBBY_HOST | LOBBY_CLIENT);
    let ended = {
        let Ok(mut s) = SCENE.try_lock() else { return };
        let was = s.busy;
        if busy && !was {
            s.started = Some(now);
            s.in_session_at_start = in_session;
            s.idle_since = None;
        } else if !busy && was {
            s.idle_since = Some(now);
        }
        s.busy = busy;
        let (playing, began) = play_step(s.playing, bits);
        if began {
            s.play_started = Some(now);
            SCENE_SEQ.fetch_add(1, Ordering::Relaxed);
        }
        s.playing = playing;
        trip_home_watch(&mut s, in_session, now);
        !busy && was
    };
    if ended && code == LOBBY_HOST && crate::solo_rules::live_epilog_bound() {
        crate::progress::report(KIND_SCENE_END, 0, String::new());
        if take_line(&HOST_END_LINES, HOST_END_LINES_MAX, "cutscene: scene-end words") {
            log::info!("cutscene: this game's scene ended; the guests are told (side channel)");
        }
    }
    if !busy && let Ok(mut hold) = HOLD.try_lock() {
        if let Some(h) = hold.as_ref().filter(|h| !h.closed) {
            let held = now.saturating_duration_since(h.since);
            if held >= PROBE_AFTER
                && crate::solo_rules::live_epilog_watch()
                && take_line(&SUMMARY_LINES, SUMMARY_LINES_MAX, "cutscene: end wait summaries")
            {
                log::info!("{}", summary_text(held, h.class, "the scene went idle without the check passing"));
            }
        }
        *hold = None;
    }
}

/// One frame of the cutscene count (pure): `(plays now, a new cutscene began)`. Plays is +0x14C bit 0; an unknown read
/// keeps the last answer (a missed read is not a new cutscene). A queued scene does not count: each cutscene is one.
fn play_step(was: bool, bits: Option<u32>) -> (bool, bool) {
    let playing = bits.map_or(was, |b| b & 1 != 0);
    (playing, playing && !was)
}

/// Whether a trip-home line is due (pure): the exit has run for [`TRIP_AFTER`] and the last line is that old.
fn trip_line_due(running_for: Duration, since_line: Option<Duration>) -> bool {
    running_for >= TRIP_AFTER && since_line.is_none_or(|d| d >= TRIP_AFTER)
}

/// Spec 2026-12-05b/01 (sweep point 7): a map exit out of a session not finished after 10 s, one line per 10 s (build 20:
/// the guest's exit sat at state 7 for its last 150 s and nothing said so).
fn trip_home_watch(s: &mut SceneTrack, in_session: bool, now: Instant) {
    let exit = crate::join_speed::map_exit_state();
    let loading = crate::join_speed::in_load();
    if !trip_running(in_session, loading, exit) || !crate::solo_rules::live_epilog_watch() {
        s.exit_since = None;
        s.exit_line = None;
        return;
    }
    let since = *s.exit_since.get_or_insert(now);
    let running_for = now.saturating_duration_since(since);
    if !trip_line_due(running_for, s.exit_line.map(|t| now.saturating_duration_since(t))) {
        return;
    }
    s.exit_line = Some(now);
    if take_line(&TRIP_LINES, TRIP_LINES_MAX, "cutscene: trip home watch") {
        log::info!(
            "cutscene: trip home not finished after {} s — map exit state {}, cutscene {}, in a load {}",
            running_for.as_secs(),
            exit.unwrap_or(0),
            state_text_cached(),
            if loading { "y" } else { "n" }
        );
    }
}

/// Whether a trip home is running for the watch (pure): out of a session, the map exit past 0, and this game in its
/// world step. Review 2026-12-05: the exit state is the last InGameStep update's, kept through a load or the title
/// screen after a map exit; build 20's stuck exit (state 7) was in the world step, with frames coming.
fn trip_running(in_session: bool, in_load: bool, exit: Option<u8>) -> bool {
    !in_session && !in_load && exit.is_some_and(|m| m != 0)
}

/// An end wait's summary line (pure): how long, the class of its last "no", and how it ended.
fn summary_text(held: Duration, class: HoldClass, how: &str) -> String {
    format!("cutscene: end wait over after {:.1} s, class {} ({how})", held.as_secs_f32(), class_text(class))
}

/// Whether a release shows the player message (pure). Review 2026-12-05: R1 closes a pending (time/lighting) hold
/// that a healthy scene may still finish by itself a few seconds later (build 20's Scion loss end wait took 5.5 s on
/// the guest; its class is not known); its cost is a moment of the old sky, so it is logged only.
fn release_shows_message(rule: Rule) -> bool {
    !matches!(rule, Rule::R1HostEnded | Rule::R1Timeout)
}

/// The probe lines a new hold starts with (pure): a later hold in the same scene carries on the scene's count.
fn probe_lines_carried(old: Option<(u32, u32)>, scene: u32) -> u32 {
    old.filter(|(s, _)| *s == scene).map_or(0, |(_, n)| n)
}

/// The fade rescue's calm (pure; spec 2026-12-05b/01 F3 with the review of 2026-12-05): this game's player active,
/// no load, no map exit past 0, no scene playing or queued; and in a session (lobby Host or Client) also at protocol 6
/// (Run 34: only normal play counts; build 20's instant join ran in a session with no load and the map exit at 0).
fn rescue_calm(in_lobby: bool, session_ingame: bool, player: bool, in_load: bool, exit: Option<u8>, busy: bool) -> bool {
    (!in_lobby || session_ingame) && player && !in_load && exit.is_none_or(|s| s == 0) && !busy
}

// ---- docs/plans/2026-12-09b/06 (PORT item 175): R5, the busy word, the 950 read line ----

/// R5 (static, 2.7.2.0): the manager's current scene is `[[[man+0xB0]]+0x10]` (the queue's head node, as its update
/// `0x140AAD0B0` reads it while +0xB8 counts one), a CSRemoIns (vtable `0x142B57058`, its RTTI). Its steps (a name and
/// handler table filled at `0x1400A1FD0`): Init `0x140AA8690`, Play_Init `0x140AA8790`, Play_WaitSoundRes `0x140AA8F70`
/// (waits for the scene's sound resource), Play_Wait `0x140AA88F0` (waits for the movie player's ready answer, then
/// sets the scene's +0x130 bit 1, the manager's 0x2), Finish, Finish_Wait. Each start step tests +0xBC bit 0x2 first
/// and ends the scene when it is set (Play_Wait sets it itself when the scene's resource is gone): the game's own
/// abort. The skip `0x140A9E5D0` acts only once bit 0x2 is on (research 2), so a scene still in its start is ended by
/// the abort flag. +0x40 is the step index (logged).
const REMO_INS_VTABLE_OFFSET: usize = 0x1_42b5_7058 - 0x1_4000_0000;
/// The scene's cutscene id.
pub(crate) const INS_ID: usize = 0xb8;
const INS_FLAGS: usize = 0xbc;
/// The object's fields read here end before this.
const INS_LEN: usize = 0x144;
const INS_ABORT: u32 = 0x2;
/// Set by its Play_Wait step when it plays, cleared by its finish.
const INS_STATE: usize = 0x130;
const INS_STARTED: u32 = 0x2;
const INS_STEP: usize = 0x40;
/// Abort writes a scene, one a second; attempts (with unreadable pointers) a scene.
const R5_WRITES: u32 = 3;
const R5_ATTEMPTS: u32 = 10;
const R5_EVERY: Duration = Duration::from_secs(1);
const R5_LINES_MAX: u32 = 60;
/// The busy word (decision 3): a guest's scene still busy after the host's ended (kind 77, unused before; a build 26
/// game logs "unknown progress kind 77" at most 3 lines a session and ignores it).
pub(crate) const KIND_SCENE_BUSY: u8 = 77;
const BUSY_WORDS_PER_SCENE: u32 = 30;
const BUSY_LINES_MAX: u32 = 60;
const MELINA_READ_LINES_MAX: u32 = 20;
static R5_LINES: AtomicU32 = AtomicU32::new(0);
static R5_MESSAGE: AtomicBool = AtomicBool::new(false);
static BUSY_LINES: AtomicU32 = AtomicU32::new(0);
static MELINA_READ: AtomicBool = AtomicBool::new(false);
static MELINA_READ_LINES: AtomicU32 = AtomicU32::new(0);
/// The host pauses its forced enemy 0x04 (enemy_sync reads it).
static SENDS_PAUSED: AtomicBool = AtomicBool::new(false);

/// R5 and the finish wait of one scene: a play count ([`SCENE_SEQ`]) and the scene object (a queued scene follows without the
/// playing bit going off).
struct StartStall {
    scene: u32,
    ins: usize,
    /// When it became the current scene.
    at: Instant,
    /// It started to play: R5 is out.
    started: bool,
    /// Since when its finish waits for the host's end.
    finish: Option<Instant>,
    attempts: u32,
    writes: u32,
    last_try: Option<Instant>,
    waiting_said: bool,
    off_said: bool,
}
static START_STALL: Mutex<Option<StartStall>> = Mutex::new(None);
/// The pointers from CSRemo to the current scene, each checked once per pointer.
static SCENE_KNOWN: Mutex<Known<5>> = Mutex::new(Known::new());
/// The scene's end word function reads as expected.
static END_WORD_OK: AtomicBool = AtomicBool::new(false);
/// A guest's busy words this busy stretch and the last one's time.
static BUSY_WORDS: Mutex<(u32, Option<Instant>)> = Mutex::new((0, None));
/// The host: each guest's busy stretch (Steam id, first word, last word).
static BUSY_PEERS: Mutex<Vec<(u64, Instant, Instant)>> = Mutex::new(Vec::new());

/// Whether the host pauses its forced enemy sync for a guest's busy scene (enemy_sync, live switch `scene_busy_pause`).
pub(crate) fn sends_paused() -> bool {
    SENDS_PAUSED.load(Ordering::Relaxed)
}

/// The host end's age when it came at or after `from` (pure).
fn end_after(end: Option<Instant>, from: Option<Instant>, now: Instant) -> Option<Duration> {
    let (end, from) = (end?, from?);
    (end >= from).then(|| now.saturating_duration_since(end))
}

/// The current scene (a CSRemoIns): the object of the queue's head node, `[[[manager+0xB0]]+0x10]`, while the manager's +0xB8
/// counts one; else why there is none.
pub(crate) fn current_ins() -> Result<usize, &'static str> {
    let base = BASE.load(Ordering::Relaxed);
    if base == 0 {
        return Err("no image base");
    }
    let mut known = SCENE_KNOWN.try_lock().map_err(|_| "busy")?;
    let mut check = |i, ptr, len| known.check(i, ptr, len, 0, crate::door_watch::readable);
    let remo = peek::<usize>(base + REMO_OFFSET);
    if !check(0, remo, 0x10) {
        return Err("CSRemo not readable");
    }
    let man = peek::<usize>(remo + 8);
    if !check(1, man, 0x150) {
        return Err("the manager not readable");
    }
    if peek::<u64>(man + 0xb8) == 0 {
        return Err("no queued scene");
    }
    let queue = peek::<usize>(man + 0xb0);
    if !check(2, queue, 8) {
        return Err("the queue not readable");
    }
    let node = peek::<usize>(queue);
    if !check(3, node, 0x18) {
        return Err("the queue's head not readable");
    }
    let ins = peek::<usize>(node + 0x10);
    if !ins.is_multiple_of(8) || !check(4, ins, INS_LEN) {
        return Err("the scene not readable");
    }
    if peek::<usize>(ins) != base + REMO_INS_VTABLE_OFFSET {
        return Err("the head is not a CSRemoIns");
    }
    Ok(ins)
}

/// Sets the current scene's abort flag (game thread). Ok(step index), or why not.
fn abort_start() -> Result<i32, &'static str> {
    let ins = current_ins()?;
    let step = peek::<i32>(ins + INS_STEP);
    // SAFETY: a readable, aligned u32 field of the game's live scene object, checked by its vtable; one atomic OR of the
    // flag its own start steps test (the game sets the same bit itself). Game thread.
    unsafe { (*((ins + INS_FLAGS) as *const AtomicU32)).fetch_or(INS_ABORT, Ordering::SeqCst) };
    Ok(step)
}

/// Ends the finish wait of the scene `ins` ([`current_ins`]; game thread).
fn give_end_word(ins: usize) -> bool {
    if !END_WORD_OK.load(Ordering::Relaxed) {
        return false;
    }
    let site = BASE.load(Ordering::Relaxed) + END_WORD_OFFSET;
    // SAFETY: the byte-checked leaf that sets one bit of its argument, the live scene object just checked by its vtable.
    unsafe { std::mem::transmute::<usize, extern "win64" fn(usize)>(site)(ins) };
    true
}

// ---- a guest's own rest scene (docs/plans/2026-12-28/07, PORT item 192) ----

/// The scene this guest's rest event started here.
struct OwnScene {
    event: u32,
    cutscene: i32,
    load: u32,
    at: Instant,
    hp: Option<i32>,
    playing_seen: bool,
    /// When its finish was let go.
    finish: Option<Instant>,
    /// When it was over.
    over: Option<Instant>,
}
static OWN: Mutex<Option<OwnScene>> = Mutex::new(None);
static OWN_LINES: AtomicU32 = AtomicU32::new(0);
const OWN_LINES_MAX: u32 = 100;
/// An own scene that did not start to play within this long is forgotten (R5 closes a stalled one at 4 s).
const OWN_START_MAX: Duration = Duration::from_secs(10);

pub(crate) fn own_line(text: impl FnOnce() -> String) {
    if take_line(&OWN_LINES, OWN_LINES_MAX, "own_scene: lines") {
        log::info!("own_scene: {}", text());
    }
}

/// Whether an own scene can be ended here (else no rest event is told "this is your world").
pub(crate) fn own_scene_can_end() -> bool {
    END_WORD_OK.load(Ordering::Relaxed)
}

/// boss_intro played `cutscene` here for this guest's own rest event.
pub(crate) fn own_scene_started(event: u32, cutscene: i32) {
    let mut own = OWN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    *own = Some(OwnScene {
        event,
        cutscene,
        load: crate::world_load::seq(),
        at: Instant::now(),
        hp: crate::solo_rules::own_hp(),
        playing_seen: false,
        finish: None,
        over: None,
    });
}

/// This guest's own scene and how long ago it ended (None: it plays, or is about to).
pub(crate) fn own_scene_run() -> Option<own_scene::OwnRun> {
    OWN.lock().ok()?.as_ref().map(|o| (o.cutscene, o.over.map(|t| t.elapsed())))
}

/// The last scene a guest's game showed, whoever started it.
struct Shown {
    cutscene: i32,
    load: u32,
    /// It started to play.
    started: bool,
    over: Option<Instant>,
}
static SHOWN: Mutex<Option<Shown>> = Mutex::new(None);

/// What this guest's own rest event does at the instruction that plays `cutscene` (game thread, inside the event's step). The
/// current scene is read now: a 0x68 of this frame may have started it.
pub(crate) fn own_start(cutscene: i32) -> own_scene::OwnStart {
    let load = crate::world_load::seq();
    let own = OWN.lock().ok().and_then(|o| o.as_ref().filter(|o| o.load == load).map(|o| (o.cutscene, o.over.map(|t| t.elapsed()))));
    let shown = match current_ins() {
        Ok(ins) if peek::<i32>(ins + INS_ID) == cutscene => Some((cutscene, None)),
        // Asked again next frame.
        Err("busy") => return own_scene::OwnStart::Wait,
        _ => SHOWN
            .lock()
            .ok()
            .and_then(|s| s.as_ref().filter(|s| s.load == load).and_then(|s| s.over.map(|t| (s.cutscene, Some(t.elapsed()))))),
    };
    own_scene::own_start(own, shown, cutscene)
}

/// Every frame, a guest: which scene plays, and when one that had started was over.
fn shown_frame(bits: Option<u32>) {
    let Some(bits) = bits else { return };
    if LOBBY_NOW.load(Ordering::Relaxed) != LOBBY_CLIENT {
        return;
    }
    let Ok(mut shown) = SHOWN.try_lock() else { return };
    match (bits & 1 != 0).then(current_ins) {
        Some(Ok(ins)) => {
            let (cutscene, load) = (peek::<i32>(ins + INS_ID), crate::world_load::seq());
            let started = peek::<u32>(ins + INS_STATE) & INS_STARTED != 0;
            match shown.as_mut().filter(|s| s.cutscene == cutscene && s.load == load && s.over.is_none()) {
                Some(s) => s.started |= started,
                None => *shown = Some(Shown { cutscene, load, started, over: None }),
            }
        }
        // Not readable this frame.
        Some(Err(_)) => {}
        None => {
            if shown.as_ref().is_some_and(|s| s.over.is_none() && !s.started) {
                *shown = None;
            } else if let Some(s) = shown.as_mut() {
                s.over.get_or_insert_with(Instant::now);
            }
        }
    }
}

/// The cutscene id of this guest's own scene while it plays.
pub(crate) fn own_scene_playing() -> Option<i32> {
    own_scene_run().filter(|(_, over)| over.is_none()).map(|(id, _)| id)
}

/// A 0x68 the host's own meeting sent before this player's began waits in the event system's queue (its event runs here and
/// stores no wait) and would play the same scene once more after it: taken off the queue by the drop rule of the read.
fn drop_queued_second() {
    let Some(run) = own_scene_run() else { return };
    let Some(sys) = event_system() else { return };
    if peek::<u64>(sys + 0x110) == 0 {
        return;
    }
    let node = peek::<usize>(peek::<usize>(sys + 0x108));
    let (event, cutscene) = (peek::<u32>(node + 0x10), peek::<i32>(node + 0x1c));
    let base = BASE.load(Ordering::Relaxed);
    if !own_scene::drop_second(Some(run), event, cutscene) || !code_reads(base + POP_QUEUED_OFFSET, &POP_QUEUED_PROLOGUE) {
        return;
    }
    // SAFETY: the byte-checked function the reader itself ends each message with, on the live, non-empty queue, on the game
    // thread.
    unsafe { std::mem::transmute::<usize, extern "win64" fn(usize)>(base + POP_QUEUED_OFFSET)(sys + 0x100) };
    own_line(|| format!("waiting 0x68 for {cutscene} dropped (own scene)"));
}

/// For the end wait's rules: an own scene has no host's end to wait for; its own finish counts as that (`since`: this end wait).
fn own_scene_finish(since: Instant) -> Option<Instant> {
    OWN.try_lock().ok()?.as_ref().filter(|o| o.over.is_none()).map(|o| o.finish.unwrap_or(since))
}

/// Every frame: the own scene's finish is let go at once, whatever the lobby says, and its end is noted.
fn own_scene_frame(bits: Option<u32>) {
    let Some(bits) = bits else { return };
    let Ok(mut guard) = OWN.try_lock() else { return };
    let Some(own) = guard.as_mut() else { return };
    if own.load != crate::world_load::seq() {
        *guard = None;
        return;
    }
    if own.over.is_some() {
        return;
    }
    match (bits & 1 != 0).then(current_ins) {
        Some(Ok(ins)) if peek::<i32>(ins + INS_ID) == own.cutscene => {
            own.playing_seen = true;
            if own_scene::waits_for_end(peek::<u32>(ins + INS_FLAGS)) && give_end_word(ins) {
                own.finish = Some(Instant::now());
                own_line(|| "end released".to_string());
            }
            return;
        }
        // Not readable this frame.
        Some(Err(_)) if own.playing_seen => return,
        // Idle, or another scene is the current one.
        _ => {}
    }
    if !own.playing_seen && own.at.elapsed() < OWN_START_MAX {
        return;
    }
    own.over = Some(Instant::now());
    let (event, id, secs, before) = (own.event, own.cutscene, own.at.elapsed().as_secs_f32(), own.hp);
    let played = own.playing_seen;
    drop(guard);
    own_line(|| {
        let hp = |v: Option<i32>| v.map_or("?".to_string(), |v| v.to_string());
        let what = if played { "over" } else { "did not start; forgotten" };
        format!("{event} scene {id} {what} after {secs:.1} s (this player's HP {} -> {})", hp(before), hp(crate::solo_rules::own_hp()))
    });
}

/// Every frame, a guest: R5 (a scene that plays but never starts) and the finish wait that nobody ends (live switch
/// `cutscene_start_stall`).
fn start_stall_frame(bits: Option<u32>) {
    let Some(bits) = bits else { return };
    if LOBBY_NOW.load(Ordering::Relaxed) != LOBBY_CLIENT || bits & 1 == 0 {
        return;
    }
    let Some(asked) = SCENE.try_lock().ok().and_then(|s| s.play_started) else { return };
    let now = Instant::now();
    let scene = SCENE_SEQ.load(Ordering::Relaxed);
    let ins = current_ins().unwrap_or(0);
    let Ok(mut g) = START_STALL.try_lock() else { return };
    let next = g.as_ref().is_none_or(|s| s.scene != scene);
    if next || g.as_ref().is_some_and(|s| ins != 0 && s.ins != 0 && s.ins != ins) {
        let at = if next { asked } else { now };
        *g = Some(StartStall {
            scene,
            ins,
            at,
            started: false,
            finish: None,
            attempts: 0,
            writes: 0,
            last_try: None,
            waiting_said: false,
            off_said: false,
        });
    }
    let Some(st) = g.as_mut() else { return };
    if ins != 0 {
        st.ins = ins;
        finish_wait(st, ins, now);
    }
    // The scene's own "started" bit, which the manager's shows one update later.
    let started = if ins != 0 { peek::<u32>(ins + INS_STATE) & INS_STARTED != 0 } else { bits & cutscene::STARTED_BIT != 0 };
    st.started |= started;
    if st.started {
        return;
    }
    let waiting = now.saturating_duration_since(st.at);
    // A scene of this player's own has nothing to do with the end of the host's.
    let host_end_ago = if own_scene_playing().is_some() { None } else { end_after(host_end_seen(), Some(st.at), now) };
    let view = cutscene::StartView { role: Role::Client, bits, waiting, started_seen: st.started, host_end_ago };
    let close = cutscene::start_stalled(view);
    let end_text = host_end_ago.map_or_else(|| "none".to_string(), |d| format!("seen {:.1} s ago", d.as_secs_f32()));
    let line = |what: &str| {
        if take_line(&R5_LINES, R5_LINES_MAX, "cutscene: start stall lines") {
            log::info!("cutscene: start stall {:.1} s in state {bits:#x} (host end {end_text}) -> {what}", waiting.as_secs_f32());
        }
    };
    let Some(close) = close else {
        if waiting >= Duration::from_secs(1) && !st.waiting_said {
            st.waiting_said = true;
            line("still waiting");
        }
        return;
    };
    if !crate::solo_rules::live_cutscene_start_stall() {
        if !st.off_said {
            st.off_said = true;
            line("would close by R5 (cutscene_start_stall is off)");
        }
        return;
    }
    if st.writes >= R5_WRITES || st.attempts >= R5_ATTEMPTS || st.last_try.is_some_and(|t| now.saturating_duration_since(t) < R5_EVERY) {
        return;
    }
    st.attempts += 1;
    st.last_try = Some(now);
    let why = match close {
        cutscene::Close::AfterHostEnd => "after the host's end",
        cutscene::Close::NoEnd => "no end seen",
    };
    match abort_start() {
        Ok(step) => {
            st.writes += 1;
            if st.writes == 1 {
                R5_MESSAGE.store(true, Ordering::Relaxed);
            }
            line(&format!("closed by R5 (abort, {why}; the scene's step {step}, write {})", st.writes));
        }
        Err(e) => line(&format!("not closed: {e} (try {})", st.attempts)),
    }
}

/// A finished scene that has waited [`cutscene::FINISH_WAIT_MAX`] for the end of the host's: let go, with no message (it is
/// over).
fn finish_wait(st: &mut StartStall, ins: usize, now: Instant) {
    let flags = peek::<u32>(ins + INS_FLAGS);
    if !own_scene::waits_for_end(flags) {
        st.finish = None;
        return;
    }
    let waited = now.saturating_duration_since(*st.finish.get_or_insert(now));
    if cutscene::finish_release(flags, waited) && crate::solo_rules::live_cutscene_start_stall() && give_end_word(ins) {
        st.finish = None;
        if take_line(&R5_LINES, R5_LINES_MAX, "cutscene: start stall lines") {
            log::info!("cutscene: finish wait {:.1} s released", waited.as_secs_f32());
        }
    }
}

/// Every frame: the guest's busy word and the host's pause (live switch `scene_busy_pause`).
fn busy_pause_frame(busy: bool) {
    let code = LOBBY_NOW.load(Ordering::Relaxed);
    let on = crate::solo_rules::live_scene_busy_pause();
    let now = Instant::now();
    if code == LOBBY_CLIENT
        && on
        && let Ok(mut w) = BUSY_WORDS.try_lock()
    {
        let started = SCENE.try_lock().ok().and_then(|s| s.started);
        busy_word(&mut w, busy, end_after(host_end_seen(), started, now), now);
    }
    let Ok(mut peers) = BUSY_PEERS.try_lock() else { return };
    let paused = code == LOBBY_HOST
        && on
        && peers.iter().any(|&(_, first, last)| cutscene::pause_holds(now.saturating_duration_since(first), now.saturating_duration_since(last)));
    if code != LOBBY_HOST {
        peers.clear();
    }
    if SENDS_PAUSED.swap(paused, Ordering::Relaxed) && !paused && take_line(&BUSY_LINES, BUSY_LINES_MAX, "cutscene: busy words") {
        let capped = peers.iter().any(|&(_, first, last)| {
            now.saturating_duration_since(last) < cutscene::PAUSE_HOLD && now.saturating_duration_since(first) >= cutscene::PAUSE_MAX
        });
        log::info!("cutscene: the host's pause of its forced enemy sync ended ({})", if capped { "capped at 10 s" } else { "no busy word for 2 s" });
    }
}

/// A guest's busy word, once a second while its scene is busy 1 s after the host's ended (at most 30 a busy stretch).
fn busy_word(w: &mut (u32, Option<Instant>), busy: bool, host_end_ago: Option<Duration>, now: Instant) {
    if !busy {
        *w = (0, None);
        return;
    }
    if w.0 >= BUSY_WORDS_PER_SCENE
        || !cutscene::busy_word_due(Role::Client, busy, host_end_ago, w.1.map(|t| now.saturating_duration_since(t)))
    {
        return;
    }
    let secs = host_end_ago.map_or(0, |d| d.as_secs() as u32);
    crate::progress::report(KIND_SCENE_BUSY, secs, String::new());
    if w.0 == 0 && take_line(&BUSY_LINES, BUSY_LINES_MAX, "cutscene: busy words") {
        log::info!("cutscene: this game's scene is still busy {secs} s after the host's end ({}) -> busy word sent", state_text_cached());
    }
    *w = (w.0 + 1, Some(now));
}

/// flag_sync's progress dispatch (game thread): a guest's scene is still busy after this game's (the host's) ended.
pub(crate) fn on_scene_busy(from: u64, secs: u32, lobby: Option<LobbyState>) {
    if lobby != Some(LobbyState::Host) || !crate::solo_rules::live_scene_busy_pause() {
        return;
    }
    let now = Instant::now();
    let Ok(mut peers) = BUSY_PEERS.lock() else { return };
    let new = busy_stretch(&mut peers, from, now);
    drop(peers);
    if new && take_line(&BUSY_LINES, BUSY_LINES_MAX, "cutscene: busy words") {
        log::info!(
            "cutscene: guest scene busy {secs} s after the host's end -> host pauses our sends to {} (forced enemy 0x04; at most 10 s)",
            unseamless_core::diagnostics::peer_tag(from)
        );
    }
}

/// One busy word into the host's list (pure): a word within [`cutscene::PAUSE_HOLD`] of the last carries the stretch
/// on, else a new stretch starts. True for a new stretch.
fn busy_stretch(peers: &mut Vec<(u64, Instant, Instant)>, from: u64, now: Instant) -> bool {
    peers.retain(|&(_, _, last)| now.saturating_duration_since(last) < cutscene::PAUSE_HOLD);
    if let Some(p) = peers.iter_mut().find(|p| p.0 == from) {
        p.2 = now;
        false
    } else {
        peers.push((from, now, now));
        true
    }
}

/// Every frame: the guest's 0x68 read for 950 (decision 4, live switch `melina_watch`; log only), from the read's flag.
fn melina_read_line() {
    if !MELINA_READ.swap(false, Ordering::Relaxed) || !take_line(&MELINA_READ_LINES, MELINA_READ_LINES_MAX, "cutscene: 950 read lines") {
        return;
    }
    let grace = crate::grace_watch::rest_grace().map_or_else(|| "none".to_string(), |(id, d)| format!("{id} at {d:.1} m"));
    let (gate, idle) = crate::objact_watch::latest_gate_and_idle().unwrap_or((None, None));
    log::info!(
        "cutscene: 0x68 read for 950 - rest grace {grace}, menu gate {}, idle word {}, cutscene {} (sit, rest age and time change: no reader in this build)",
        gate.map_or_else(|| "?".to_string(), |g| format!("{g:#x}")),
        idle.map_or_else(|| "?".to_string(), |i| format!("{i:#x}")),
        state_text_cached()
    );
}

/// flag_sync's progress dispatch (game thread): the host's scene ended (a guest).
pub(crate) fn on_host_scene_end(lobby: Option<LobbyState>) {
    if lobby != Some(LobbyState::Client) {
        return;
    }
    if let Ok(mut g) = HOST_END_WORD.lock() {
        *g = Some(Instant::now());
    }
    if take_line(&HOST_END_LINES, HOST_END_LINES_MAX, "cutscene: scene-end words") {
        log::info!("cutscene: the host's scene ended (side channel)");
    }
}

/// The newest sign of the host's scene ending: its scene-end word, or the game's own end message (0x66) read here.
pub fn host_end_seen() -> Option<Instant> {
    let word = HOST_END_WORD.try_lock().ok().and_then(|g| *g);
    word.max(crate::net_trace::last_host_end())
}

/// The end wait's inputs, read in the hook (field reads only; every pointer beyond the check's own reads is checked).
#[derive(Clone, Copy, PartialEq, Debug)]
struct Probe {
    player: bool,
    area_busy: u32,
    /// FieldArea +0x180 (lighting id), +0x184 (its time, raw bits), +0x188 (clock flag and target), +0x18C (issued).
    block: (u16, u32, u32, u8),
    chain: u8,
    /// WorldChrMan +0x1E524 (rebuild state), +0x1E528, +0x1E530 (ready byte).
    chr: Option<(u32, u32, u8)>,
    /// WorldAreaTime +0x45 (a change in progress), +0x28/+0x2C/+0x30 (target time), +0x114.
    time: Option<(u8, i32, i32, i32, u32)>,
    /// The clock check's graphics byte.
    gfx: Option<u8>,
    /// The lighting controller: +0x18, +0xF5, +0xF8, and the queue words +0x0/+0x2/+0xC/+0xE.
    light: Option<(u32, u8, u8, [i16; 4])>,
}

fn read_probe(base: usize, area: usize) -> Probe {
    let wcm = peek::<usize>(base + EPILOG_CHR_MAN_OFFSET);
    let mut p = Probe {
        player: wcm >= 0x10000 && peek::<usize>(wcm + 0x1e508) != 0,
        area_busy: peek::<u32>(area + 0x118),
        block: (peek::<u16>(area + 0x180), peek::<u32>(area + 0x184), peek::<u32>(area + 0x188), peek::<u8>(area + 0x18c)),
        chain: AREA_RESULT.load(Ordering::Relaxed),
        chr: None,
        time: None,
        gfx: None,
        light: None,
    };
    let Ok(mut known) = PROBE_KNOWN.try_lock() else { return p };
    let load = PROBE_KEY;
    if known.check(0, wcm, 0x40, load, |w, len| crate::door_watch::readable(w + 0x1e500, len)) {
        p.chr = Some((peek::<u32>(wcm + 0x1e524), peek::<u32>(wcm + 0x1e528), peek::<u8>(wcm + 0x1e530)));
    }
    let time = peek::<usize>(base + EPILOG_AREA_TIME_OFFSET);
    if known.check(1, time, 0x118, load, crate::door_watch::readable) {
        p.time = Some((
            peek::<u8>(time + 0x45),
            peek::<i32>(time + 0x28),
            peek::<i32>(time + 0x2c),
            peek::<i32>(time + 0x30),
            peek::<u32>(time + 0x114),
        ));
    }
    let gfx = peek::<usize>(base + EPILOG_GRAPHICS_OFFSET);
    if known.check(2, gfx, 0x18, load, crate::door_watch::readable) {
        let node = peek::<usize>(gfx + 0x10);
        if known.check(3, node, 0x728, load, crate::door_watch::readable) {
            let leaf = peek::<usize>(node + 0x720);
            if known.check(4, leaf, 0x31, load, crate::door_watch::readable) {
                p.gfx = Some(peek::<u8>(leaf + 0x30));
            }
        }
    }
    let light = peek::<usize>(base + EPILOG_LIGHTING_OFFSET);
    if known.check(5, light, 0x100, load, crate::door_watch::readable) {
        p.light = Some((
            peek::<u32>(light + 0x18),
            peek::<u8>(light + 0xf5),
            peek::<u8>(light + 0xf8),
            [peek::<i16>(light), peek::<i16>(light + 0x2), peek::<i16>(light + 0xc), peek::<i16>(light + 0xe)],
        ));
    }
    p
}

/// The probe's fields for a line (pure).
fn probe_text(p: &Probe) -> String {
    let chain = match p.chain {
        0 => "fail",
        1 => "pass",
        AREA_UNHOOKED => "unhooked",
        _ => "not run",
    };
    let chr = p.chr.map_or_else(|| "?".to_string(), |(r, x, ready)| format!("{r} (+0x1E528 {x:#x}) ready {ready}"));
    let time = p.time.map_or_else(|| "?".to_string(), |(c, h, m, s, x)| format!("{c} target {h}:{m}:{s} (+0x114 {x:#x})"));
    let gfx = p.gfx.map_or_else(|| "?".to_string(), |g| g.to_string());
    let light = p.light.map_or_else(
        || "?".to_string(),
        |(a, b, c, q)| format!("+0x18 {a:#x} +0xF5 {b} +0xF8 {c} queue {} {} {} {}", q[0], q[1], q[2], q[3]),
    );
    format!(
        "player {}, area+0x118 {:#x}, end block {:#x} {} {:#x} {}, area chain {chain}, chr rebuild {chr}, time change {time} gfx {gfx}, light {light}",
        if p.player { "y" } else { "n" },
        p.area_busy,
        p.block.0,
        f32::from_bits(p.block.1),
        p.block.2,
        p.block.3,
    )
}

fn class_text(c: HoldClass) -> &'static str {
    match c {
        HoldClass::Pending => "pending",
        HoldClass::Area => "area",
    }
}

/// A rule as the end lines name it (pure).
fn rule_text(rule: Rule, host_end_age: Option<Duration>, map_exit: u8) -> String {
    match rule {
        Rule::R1HostEnded => format!("R1 (host ended {:.1} s ago)", host_end_age.unwrap_or_default().as_secs_f32()),
        Rule::R1Timeout => "R1 (3 s)".to_string(),
        Rule::R2NoSession => "R2 (no session)".to_string(),
        Rule::R3MapExit => format!("R3 (map exit {map_exit})"),
        Rule::R4Area => "R4 (area, 20 s)".to_string(),
    }
}

/// Whether a probe line is written now (pure): the per-scene budget is left, a second passed since the last one (or
/// none yet), and the read values changed (or none written yet).
fn probe_due(lines_this_scene: u32, since_last: Option<Duration>, changed: bool) -> bool {
    lines_this_scene < PROBE_PER_SCENE && since_last.is_none_or(|d| d >= PROBE_EVERY) && changed
}

/// Both end-wait hooks, when one of their switches is on at start (each call reads the switches again).
fn install_end_wait(base: usize) {
    if !crate::solo_rules::live_epilog_bound() && !crate::solo_rules::live_epilog_watch() {
        log::info!("cutscene_watch: the end-wait hooks are not installed (epilog_bound and epilog_watch are off)");
        return;
    }
    let (ready, chain) = (base + EPILOG_READY_OFFSET, base + AREA_CHAIN_OFFSET);
    if !code_reads(ready, &EPILOG_READY_PROLOGUE) {
        log::warn!("cutscene_watch: the end-wait hooks do not read as expected — cutscene ends are not bounded");
        return;
    }
    // The area chain first. Review 2026-12-05: without it the check is still wrapped, for the probe and the summaries;
    // only the releases (F2) are off, as a pending hold could not be told from a failing chain.
    if !code_reads(chain, &AREA_CHAIN_PROLOGUE) {
        log::warn!(
            "cutscene_watch: the end wait's area chain does not read as expected — cutscene ends are not bounded (the end wait is only logged)"
        );
    } else {
        // SAFETY: a byte-checked function entry; the moved instructions are the checked ones (the stack probe call is
        // relocated by the hook library); the body calls the original first, with its own arguments, every time.
        match unsafe { crate::hook::place_retn("cutscene_watch: the end wait's area chain", chain, area_chain_hook, CallbackOption::None, HookFlags::empty()) } {
            Ok(h) => {
                std::mem::forget(h);
                CHAIN_HOOKED.store(true, Ordering::Relaxed);
                log::info!("cutscene_watch: the end wait's area chain hooked at {chain:#x}");
            }
            Err(e) => log::warn!(
                "cutscene_watch: hooking the end wait's area chain failed: {e:?} — cutscene ends are not bounded (the end wait is only logged)"
            ),
        }
    }
    // SAFETY: a byte-checked function entry with no relative operand in the moved bytes; the body calls the original
    // first, with its own argument, every time.
    match unsafe { crate::hook::place_retn("cutscene_watch: the cutscene end wait (world ready)", ready, epilog_ready_hook, CallbackOption::None, HookFlags::empty()) } {
        Ok(h) => {
            std::mem::forget(h);
            log::info!("cutscene_watch: the cutscene end wait (world ready) hooked at {ready:#x}");
        }
        Err(e) => log::warn!("cutscene_watch: hooking the cutscene end wait (world ready) failed: {e:?} — cutscene ends are not bounded"),
    }
}

/// The area chain, wrapped: its answer is kept for the world-ready check's call it ran in (its one caller).
fn area_chain_hook(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only): rcx FieldArea, rdx the area object, rsp the return address.
    let r = unsafe { &*regs };
    let base = BASE.load(Ordering::Relaxed);
    let ours = base != 0 && r.rsp != 0 && peek::<usize>(r.rsp as usize) == base + AREA_CHAIN_RETURN;
    // SAFETY: the byte-checked original (two register arguments), called first, always.
    let raw = unsafe { std::mem::transmute::<usize, extern "win64" fn(u64, u64) -> u64>(ori)(r.rcx, r.rdx) };
    if ours {
        AREA_RESULT.store(u8::from(raw as u8 != 0), Ordering::Relaxed);
    }
    raw as usize
}

/// The world-ready check, wrapped: the original runs first, always; only for the end step's call and a "no" may the
/// end wait be closed.
fn epilog_ready_hook(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only): rcx FieldArea, rsp the return address.
    let r = unsafe { &*regs };
    let area = r.rcx as usize;
    let base = BASE.load(Ordering::Relaxed);
    let ours = base != 0 && r.rsp != 0 && peek::<usize>(r.rsp as usize) == base + EPILOG_READY_RETURN;
    if ours {
        AREA_RESULT.store(if CHAIN_HOOKED.load(Ordering::Relaxed) { AREA_NOT_RUN } else { AREA_UNHOOKED }, Ordering::Relaxed);
    }
    // SAFETY: the byte-checked original (one register argument), called first, always.
    let raw = unsafe { std::mem::transmute::<usize, extern "win64" fn(usize) -> u64>(ori)(area) };
    if !ours || area < 0x10000 {
        return raw as usize;
    }
    match catch_unwind(AssertUnwindSafe(|| after_end_wait(base, area, raw as u8 != 0))) {
        Ok(true) => 1,
        _ => raw as usize,
    }
}

/// After the end step's call of the world-ready check: the hold's bookkeeping, the probe, and a release (true).
fn after_end_wait(base: usize, area: usize, passed: bool) -> bool {
    let now = Instant::now();
    let scene = SCENE_SEQ.load(Ordering::Relaxed);
    let Ok(mut hold) = HOLD.try_lock() else { return false };
    let watch = crate::solo_rules::live_epilog_watch();
    if passed {
        if let Some(h) = hold.as_mut().filter(|h| !h.closed) {
            h.closed = true;
            let held = now.saturating_duration_since(h.since);
            if held >= PROBE_AFTER && watch && take_line(&SUMMARY_LINES, SUMMARY_LINES_MAX, "cutscene: end wait summaries") {
                log::info!("{}", summary_text(held, h.class, "by itself"));
            }
        }
        return false;
    }
    if hold.as_ref().is_none_or(|h| h.scene != scene || h.closed) {
        let carried = probe_lines_carried(hold.as_ref().map(|h| (h.scene, h.probe_lines)), scene);
        *hold = Some(Hold {
            scene,
            since: now,
            closed: false,
            saw_session: false,
            would_said: false,
            class: HoldClass::Area,
            probe_last: None,
            probe_at: None,
            probe_lines: carried,
        });
    }
    let Some(h) = hold.as_mut() else { return false };
    let lobby = LOBBY_NOW.load(Ordering::Relaxed);
    h.saw_session |= matches!(lobby, LOBBY_HOST | LOBBY_CLIENT);
    // The host's end counts from this cutscene's start (a chained one's earlier end says nothing about it).
    let (started, at_start) = SCENE
        .try_lock()
        .ok()
        .and_then(|s| s.play_started.or(s.started).map(|t| (t, s.in_session_at_start)))
        .unwrap_or((h.since, false));
    let (role, session) = role_and_session(lobby, at_start, h.saw_session);
    // The class: the check's own inputs, which it read in this very call (FieldArea is its argument, WorldChrMan its
    // static); the area chain's answer from its wrapper.
    let wcm = peek::<usize>(base + EPILOG_CHR_MAN_OFFSET);
    let player = wcm >= 0x10000 && peek::<usize>(wcm + 0x1e508) != 0;
    let chain_hooked = CHAIN_HOOKED.load(Ordering::Relaxed);
    let chain = match AREA_RESULT.load(Ordering::Relaxed) {
        0 => Chain::Fail,
        1 => Chain::Pass,
        _ => Chain::NotRun,
    };
    let pending = unseamless_core::cutscene::block_pending(peek::<u16>(area + 0x180), peek::<u8>(area + 0x188));
    let class = unseamless_core::cutscene::hold_class(player, peek::<u32>(area + 0x118), chain, pending);
    h.class = class;
    let held = now.saturating_duration_since(h.since);
    let end_age = unseamless_core::cutscene::host_end_age(own_scene_finish(h.since).or_else(host_end_seen), started, now);
    let exit = crate::join_speed::map_exit_state().unwrap_or(0);
    let released = RELEASED_SCENE.load(Ordering::Relaxed) == scene;
    let action = unseamless_core::cutscene::end_wait_action(role, session, class, held, end_age, exit, released);
    if watch && held >= PROBE_AFTER {
        let since_last = h.probe_at.map(|t| now.saturating_duration_since(t));
        // Read only when a line could be written (at most once a second).
        if probe_due(h.probe_lines, since_last, true) {
            let p = read_probe(base, area);
            if probe_due(h.probe_lines, since_last, h.probe_last != Some(p))
                && take_line(&PROBE_LINES, PROBE_LINES_MAX, "cutscene: end wait probe")
            {
                h.probe_last = Some(p);
                h.probe_at = Some(now);
                h.probe_lines += 1;
                log::info!("cutscene: end wait {:.1} s — {} — class {}", held.as_secs_f32(), probe_text(&p), class_text(class));
            }
        }
    }
    let EndWait::Release(rule) = action else { return false };
    let text = rule_text(rule, end_age, exit);
    if !crate::solo_rules::live_epilog_bound() || !chain_hooked {
        if watch && !h.would_said && take_line(&SUMMARY_LINES, SUMMARY_LINES_MAX, "cutscene: end wait summaries") {
            h.would_said = true;
            let why = if chain_hooked { "switch epilog_bound off" } else { "the area chain is not hooked" };
            log::info!("cutscene: end wait {:.1} s would be closed by rule {text} ({why}; it waits)", held.as_secs_f32());
        }
        return false;
    }
    // Review 2026-12-05: the fields as they held the wait, read before the clears below.
    let fields = probe_text(&read_probe(base, area));
    // The check's own success clears (its 16-byte copy leaves +0x182, +0x183 and +0x18D..+0x18F as padding).
    // SAFETY: FieldArea, the live object the game passed to this call, which reads and writes these fields of itself.
    unsafe {
        ((area + 0x180) as *mut u16).write_volatile(0xFFFF);
        ((area + 0x184) as *mut f32).write_volatile(0.0);
        ((area + 0x188) as *mut u32).write_volatile(0);
        ((area + 0x18c) as *mut u8).write_volatile(0);
    }
    RELEASED_SCENE.store(scene, Ordering::Relaxed);
    h.closed = true;
    if release_shows_message(rule) {
        RELEASE_MESSAGE.store(true, Ordering::Relaxed);
    }
    log::warn!(
        "cutscene: closed this game's cutscene end ({text}, class {}, held {:.1} s) — {fields}",
        class_text(class),
        held.as_secs_f32()
    );
    if watch && take_line(&SUMMARY_LINES, SUMMARY_LINES_MAX, "cutscene: end wait summaries") {
        log::info!("{}", summary_text(held, class, &format!("closed by rule {text}")));
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_busy_word_within_two_seconds_carries_the_stretch_on() {
        let t0 = Instant::now();
        let mut peers = Vec::new();
        assert!(busy_stretch(&mut peers, 7, t0));
        assert!(!busy_stretch(&mut peers, 7, t0 + Duration::from_millis(1000)));
        assert_eq!(peers, vec![(7, t0, t0 + Duration::from_millis(1000))]);
        assert!(busy_stretch(&mut peers, 9, t0 + Duration::from_millis(1500)));
        // 2 s without a word: the next one starts a new stretch.
        assert!(busy_stretch(&mut peers, 7, t0 + Duration::from_millis(3000)));
        assert_eq!(peers.iter().find(|p| p.0 == 7).map(|p| p.1), Some(t0 + Duration::from_millis(3000)));
        // The host's end counts only when it came after this scene began.
        assert_eq!(end_after(Some(t0), Some(t0 + Duration::from_secs(1)), t0 + Duration::from_secs(2)), None);
        assert_eq!(end_after(Some(t0 + Duration::from_secs(1)), Some(t0), t0 + Duration::from_secs(3)), Some(Duration::from_secs(2)));
        assert_eq!(end_after(None, Some(t0), t0), None);
    }

    #[test]
    fn a_skip_from_the_map_exit_says_so() {
        assert_eq!(
            skip_text(0xafce38, Some(LobbyState::Host)),
            "skip requested (caller rva 0xafce38: the game's map exit, not a player; lobby Some(Host))"
        );
        assert_eq!(
            skip_text(0x8bdce7, Some(LobbyState::Client)),
            "skip requested (caller rva 0x8bdce7; lobby Some(Client); in a session only the host's skip counts)"
        );
        assert!(!skip_text(0, None).contains("map exit"));
    }

    #[test]
    fn the_progress_kind_for_the_hosts_scene_end_is_free() {
        let others = [
            crate::show_players::KIND_LOADED,
            crate::follow_host::KIND_MOVED,
            crate::session_flow::KIND_SESSION,
            crate::spectate_items::KIND_ITEMS,
            crate::respawn_target::KIND_SPOT,
            crate::spectate_hud::KIND_WATCHING,
            crate::spectate_hud::KIND_VITALS,
            crate::net_watch::KIND_LOADING,
            crate::travel::KIND_TRAVEL,
            crate::travel::KIND_TRAVEL_START,
            crate::talk_sync::KIND_LINE,
            crate::talk_sync::KIND_END,
            crate::solo_rules::KIND_OWNERS_PLEASE,
            crate::instant_join::KIND_REST,
            crate::ending::KIND_ENDING,
            crate::items_both::KIND_TREASURE,
            crate::items_both::KIND_EVENT_LOT,
            crate::grace_map::KIND_GRACE_MAP,
            unseamless_core::protocol::progress_kind::GRACE,
        ];
        assert_eq!(KIND_SCENE_END, 33);
        assert!(!others.contains(&KIND_SCENE_END));
        // flag_sync's own kinds lie in 2..=31 and 40..=47 (7 kept unused).
        assert!(!(2..=32).contains(&KIND_SCENE_END) && !(40..=47).contains(&KIND_SCENE_END));
    }

    #[test]
    fn a_scene_is_busy_while_it_plays_or_one_is_queued() {
        assert!(!busy_of(None), "unknown reads as not busy");
        assert!(!busy_of(Some((0, 0))));
        assert!(!busy_of(Some((0x400, 0))), "only bit 0 is playing");
        assert!(busy_of(Some((0x401, 0))), "build 20's stuck end wait");
        assert!(busy_of(Some((0, 1))), "a queued scene (the chained Scion cutscenes)");
    }

    #[test]
    fn idle_counts_from_the_scenes_end_and_is_long_with_none_seen() {
        let now = Instant::now();
        assert_eq!(idle_from(true, None, now), Duration::ZERO);
        assert_eq!(idle_from(true, Some(now), now), Duration::ZERO);
        assert_eq!(idle_from(false, None, now), Duration::MAX);
        let later = now + Duration::from_millis(1500);
        assert_eq!(idle_from(false, Some(now), later), Duration::from_millis(1500));
    }

    #[test]
    fn the_session_state_follows_the_lobby_and_the_scenes_start() {
        assert_eq!(role_and_session(LOBBY_HOST, false, false), (Role::Host, Session::In));
        assert_eq!(role_and_session(LOBBY_CLIENT, true, true), (Role::Client, Session::In));
        // Build 20's guest: the scene began in the session, the session is gone now.
        assert_eq!(role_and_session(LOBBY_OTHER, true, false), (Role::Alone, Session::Left));
        assert_eq!(role_and_session(LOBBY_UNKNOWN, false, true), (Role::Alone, Session::Left));
        // Plain single-player play.
        assert_eq!(role_and_session(LOBBY_OTHER, false, false), (Role::Alone, Session::Never));
        assert_eq!(role_and_session(LOBBY_UNKNOWN, false, false), (Role::Alone, Session::Never));
    }

    #[test]
    fn the_rules_are_named_as_the_spec_writes_them() {
        assert_eq!(rule_text(Rule::R1HostEnded, Some(Duration::from_millis(1250)), 0), "R1 (host ended 1.2 s ago)");
        assert_eq!(rule_text(Rule::R1Timeout, None, 0), "R1 (3 s)");
        assert_eq!(rule_text(Rule::R2NoSession, None, 7), "R2 (no session)");
        assert_eq!(rule_text(Rule::R3MapExit, None, 7), "R3 (map exit 7)");
        assert_eq!(rule_text(Rule::R4Area, None, 0), "R4 (area, 20 s)");
    }

    #[test]
    fn a_probe_line_needs_a_change_a_second_and_budget() {
        assert!(probe_due(0, None, true));
        assert!(!probe_due(0, None, false), "nothing changed");
        assert!(!probe_due(3, Some(Duration::from_millis(999)), true), "at most one a second");
        assert!(probe_due(3, Some(Duration::from_secs(1)), true));
        assert!(!probe_due(PROBE_PER_SCENE, None, true), "60 a scene");
    }

    #[test]
    fn a_trip_home_line_comes_every_10_s_after_10_s() {
        assert!(!trip_line_due(Duration::from_secs(9), None));
        assert!(trip_line_due(Duration::from_secs(10), None));
        assert!(!trip_line_due(Duration::from_secs(15), Some(Duration::from_secs(5))));
        assert!(trip_line_due(Duration::from_secs(20), Some(Duration::from_secs(10))));
    }

    #[test]
    fn the_probe_line_names_every_input() {
        let mut p = Probe {
            player: true,
            area_busy: 0,
            block: (0x1234, 15.0f32.to_bits(), 0x0016_0001, 1),
            chain: 1,
            chr: Some((2, 0, 0)),
            time: Some((1, 22, 30, 0, 0)),
            gfx: Some(0),
            light: Some((3, 1, 0, [1, -1, 0, -1])),
        };
        let text = probe_text(&p);
        for part in [
            "player y",
            "area+0x118 0x0",
            "end block 0x1234 15 0x160001 1",
            "area chain pass",
            "chr rebuild 2",
            "ready 0",
            "time change 1 target 22:30:0",
            "gfx 0",
            "light +0x18 0x3 +0xF5 1 +0xF8 0 queue 1 -1 0 -1",
        ] {
            assert!(text.contains(part), "{part} in {text}");
        }
        p.chain = AREA_NOT_RUN;
        p.chr = None;
        p.time = None;
        p.gfx = None;
        p.light = None;
        let text = probe_text(&p);
        assert!(text.contains("area chain not run") && text.contains("chr rebuild ?") && text.contains("light ?"), "{text}");
        p.chain = AREA_UNHOOKED;
        assert!(probe_text(&p).contains("area chain unhooked"));
    }

    #[test]
    fn a_trip_home_is_watched_only_in_the_world_step_out_of_a_session() {
        // Build 20's guest: out of the session, no load, the exit stuck at 7.
        assert!(trip_running(false, false, Some(7)));
        assert!(!trip_running(false, true, Some(7)), "a load or the title after a map exit keeps the last state");
        assert!(!trip_running(true, false, Some(7)), "in a session");
        assert!(!trip_running(false, false, Some(0)));
        assert!(!trip_running(false, false, None));
    }

    #[test]
    fn an_end_summary_names_the_class() {
        let t = summary_text(Duration::from_millis(5500), HoldClass::Area, "by itself");
        assert_eq!(t, "cutscene: end wait over after 5.5 s, class area (by itself)");
        assert!(summary_text(Duration::from_secs(1), HoldClass::Pending, "closed by rule R1 (3 s)").contains("class pending"));
    }

    #[test]
    fn only_releases_beyond_r1_show_the_player_message() {
        assert!(!release_shows_message(Rule::R1HostEnded));
        assert!(!release_shows_message(Rule::R1Timeout));
        assert!(release_shows_message(Rule::R2NoSession));
        assert!(release_shows_message(Rule::R3MapExit));
        assert!(release_shows_message(Rule::R4Area));
    }

    #[test]
    fn the_probe_budget_is_per_scene_not_per_hold() {
        assert_eq!(probe_lines_carried(None, 4), 0);
        assert_eq!(probe_lines_carried(Some((4, 37)), 4), 37, "a second hold after a release in the same scene");
        assert_eq!(probe_lines_carried(Some((3, 60)), 4), 0, "a new scene");
    }

    #[test]
    fn chained_cutscenes_each_get_their_own_end_wait_bound() {
        // Review 2026-12-05b: the Scion's chained cutscenes, the second queued while the first plays (bits, queue).
        let frames = [(0x401, 0), (0x401, 1), (0, 1), (0x401, 0), (0x401, 0), (0, 0)];
        let (mut busy_edges, mut was_busy, mut playing, mut seq) = (0, false, false, 0u32);
        let mut seqs = Vec::new();
        for (bits, queued) in frames {
            let busy = busy_of(Some((bits, queued)));
            busy_edges += u32::from(busy && !was_busy);
            was_busy = busy;
            let (now, began) = play_step(playing, Some(bits));
            playing = now;
            seq += u32::from(began);
            seqs.push(seq);
        }
        assert_eq!(busy_edges, 1, "one busy stretch, no idle frame between them");
        assert_eq!(seqs, [1, 1, 1, 2, 2, 2], "two cutscenes");
        // The first one's end wait was released (scene 1): the second's still has every rule, the 20 s R4 included.
        let released = 1;
        let action = |scene: u32| {
            unseamless_core::cutscene::end_wait_action(
                Role::Client,
                Session::In,
                HoldClass::Area,
                Duration::from_secs(20),
                None,
                0,
                released == scene,
            )
        };
        assert_eq!(action(1), EndWait::Wait, "at most one release per cutscene");
        assert_eq!(action(2), EndWait::Release(Rule::R4Area));
        // A missed read is not a new cutscene.
        assert_eq!(play_step(true, None), (true, false));
        assert_eq!(play_step(false, None), (false, false));
        assert_eq!(play_step(true, Some(0x401)), (true, false));
    }

    #[test]
    fn the_rescue_keeps_the_session_protocol_test() {
        // Out of a session: this game's own state only (build 20's guest going home).
        assert!(rescue_calm(false, false, true, false, Some(0), false));
        assert!(rescue_calm(false, false, true, false, None, false));
        // In a session: protocol 6 still needed (an instant join's wait: no load, the exit at 0).
        assert!(!rescue_calm(true, false, true, false, Some(0), false));
        assert!(rescue_calm(true, true, true, false, Some(0), false));
        // Never in a load, a map exit, a scene or without the player.
        assert!(!rescue_calm(false, false, true, true, Some(0), false));
        assert!(!rescue_calm(false, false, true, false, Some(7), false));
        assert!(!rescue_calm(true, true, true, false, Some(0), true));
        assert!(!rescue_calm(false, false, false, false, Some(0), false));
    }

    /// Event 950's cutscene instruction as build 20's dump shows it (2002[3]: 60420000, method 16, player 10000).
    #[test]
    fn the_event_instruction_line_names_the_cutscene_and_method() {
        let args = [0xa0, 0xef, 0x99, 0x03, 0x10, 0x00, 0x00, 0x00, 0x10, 0x27, 0x00, 0x00];
        assert_eq!(
            event_instruction_text(950, 0, 0x1234, 3, 12, Some(&args), Some(LobbyState::Host)),
            "cutscene: event instruction (bank 2002) in event 950: args a0ef99031000000010270000 (lobby Some(Host); 2002[3], 12 argument bytes, cutscene 60420000 method 16, target 10000; event slot 0 key 0x1234)"
        );
        let short = event_instruction_text(950, 0, 0x1234, 3, 8, Some(&args[..8]), None);
        assert!(short.contains("cutscene 60420000 method 16; event slot"), "no target word: {short}");
        let line = event_instruction_text(950, 0, 0, 3, 12, None, None);
        assert!(line.contains("args (not read) (lobby None; 2002[3], 12 argument bytes; event slot 0"), "{line}");
    }

    /// The script path reads argument bytes only inside the file's argument data (review of spec 05: no OS memory
    /// question per cutscene instruction).
    #[test]
    fn instruction_arguments_are_read_only_inside_the_file() {
        assert!(args_in_file(0, 12, 12));
        assert!(args_in_file(0x40, 12, 0x100));
        assert!(!args_in_file(0xf8, 12, 0x100), "past the argument data");
        assert!(!args_in_file(0, 0, 0x100), "nothing to read");
        assert!(!args_in_file(u64::MAX - 4, 12, u64::MAX), "an offset that wraps");
        assert!(MELINA_CUTSCENES.contains(&60_420_005) && !MELINA_CUTSCENES.contains(&60_420_008));
    }

    fn slot(event: u32, key: u32, waiting: bool) -> WaitSlot {
        WaitSlot { event, slot: 0, key, args: if waiting { 0x7ff4_0000_1000 } else { 0 }, len: 12, ins: if waiting { 3 } else { u32::MAX } }
    }

    /// The guest consumer's four cases (static reading of 0x14058A4B0).
    #[test]
    fn a_read_is_matched_against_the_one_stored_wait() {
        assert_eq!(read_outcome(None, 950, 7, false), "the event system was not readable");
        assert!(read_outcome(Some(slot(0, 0, false)), 950, 7, false).starts_with("no wait stored: queued"));
        assert_eq!(read_outcome(Some(slot(950, 7, true)), 950, 7, true), "the stored wait matches: the waiting event resumes");
        // 2026-12-10: a world reset had ended the event, and the line still said it resumes.
        assert!(read_outcome(Some(slot(950, 7, true)), 950, 7, false).contains("waits no more"));
        assert!(read_outcome(Some(slot(950, 8, true)), 950, 7, true).starts_with("another event's wait is stored"));
        assert!(read_outcome(Some(slot(951, 7, true)), 950, 7, true).starts_with("another event's wait is stored"));
    }

    /// A read's line waits for the slot to change, at most 3 s.
    #[test]
    fn a_read_line_waits_for_the_slot_to_change() {
        let a = Some(slot(950, 7, true));
        let b = Some(slot(0, 0, false));
        assert!(!read_settled(a, a, Duration::from_millis(100)));
        assert!(read_settled(a, b, Duration::from_millis(16)));
        assert!(read_settled(a, a, WAIT_READ_SETTLE));
        assert!(read_settled(None, b, Duration::ZERO));
    }

    #[test]
    fn the_read_line_reads_as_specified() {
        let read = WaitRead { event: 950, key: 7, cutscene: 60420005, before: Some(slot(950, 7, true)), waits: true, at: Instant::now() };
        let line = wait_read_text(&read, Some(slot(0, 0, false)), Duration::from_millis(17));
        assert_eq!(
            line,
            "cutscene: 0x68 read: event 950 key 0x7 cutscene 60420005: wait slot event 950 slot 0 key 0x7 instruction 2002[3] (12 argument bytes) -> empty (event 0 key 0x0 instruction 0xffffffff) (17 ms later), a waiting event yes at the read; the stored wait matches: the waiting event resumes"
        );
        let read = WaitRead { before: Some(slot(0, 0, false)), ..read };
        assert!(wait_read_text(&read, None, Duration::ZERO).contains("-> unreadable (0 ms later), a waiting event no at the read"));
    }
}
