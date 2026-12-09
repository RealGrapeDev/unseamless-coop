//! Fork (2026-12-03): shared spirits without ghosts. Owner: "Look into the known gap ... if the spirit's owner travels
//! or reloads after a death, the game sends no 'remove' message", then "Add the gap fixes once the research is in".
//!
//! Static analysis of 2.7.2.0 (docs/PORT-2.7.2.0.md item 77). Spirit sharing (solo_feel.rs) makes the game send a
//! spirit's create (0x4E, `0x140CA1030`) and, when the owner removes it in play, its delete (0x4F, `0x140CA1110`).
//! Three gaps, each fixed here (switch `spirit_cleanup`):
//! - every load tears the owner's whole WorldChrMan down (`0x14050C560`, from the FieldArea destructor), spirits and
//!   BuddyMan with it, without the per-spirit removal that sends 0x4F: travel, a warp, a death reload and quitting
//!   left a copy on the other game. The owner's spirit handles are noted every frame (BuddyMan+0x78: owner key ->
//!   list of ChrIns, handle at ChrIns+8) and a 0x4F is sent for each at the teardown's entry;
//! - a receiver that already holds a character at the create's handle (a ghost, or a handle reused after a reload)
//!   had the create re-initialise it and file it twice (a later delete left a freed entry behind): the copy at that
//!   handle is deleted first (`0x1404B7080`), and a create whose handle still names another character is dropped;
//! - a create refused because the owner was not loaded yet (a member mid-load) is never sent again: each create
//!   record (0x48 bytes) is kept, and 3 s after another member says it finished a load (show_players' notice) the
//!   live spirits' creates are sent again.
//!
//! Build 25 (docs/plans/2026-12-08/06-spirit-ashes-in-co-op.md, PORT item 148, live switch `spirit_slots`): a create
//! never removes this game's own characters. Whatever sits at its handle is deleted first only when it is a copy of the
//! same owner's spirit (a ghost or a re-send); this game's own spirit, its main player, another owner's copy or anything
//! that is not a spirit copy keeps its entry and the create is dropped (logged). When such an entry frees, this game
//! sends `KIND_SPIRIT_ROOM` with that handle folded into its id, and only the owner of that create sends it again.
//! Each own spirit removal (the delete send) is logged with its caller and whether a member joined or left in the last
//! 2 s. Review of build 25: a copy whose owner's character was seen here and then stays gone (a guest that left: its
//! game sends no delete once the lobby is gone) is deleted here, after 5 s when a member left, else after 30 s; the
//! waiting list and the copies are forgotten at a load and at the session's end; the build 25 lines have their own
//! budget, so build 24's lines keep theirs.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use eldenring::cs::{CSChrPhysicsModule, ChrIns, ChrInsModuleContainer};
use ilhook::x64::{CallbackOption, HookFlags, Registers};

use unseamless_core::spirits::{self, EntryKind};

use crate::solo_rules::{Live, live};

const SHARE_WCM_OFFSET: usize = 0x1_43d6_d018 - 0x1_4000_0000;
const SHARE_SM_OFFSET: usize = 0x1_43d8_1560 - 0x1_4000_0000;
/// Create 0x4E sent: `(unused, &record)`.
const SHARE_CREATE_SEND_OFFSET: usize = 0x1_40ca_1030 - 0x1_4000_0000;
const SHARE_CREATE_SEND_PROLOGUE: [u8; 15] = [0x40, 0x57, 0x48, 0x83, 0xEC, 0x50, 0x48, 0xC7, 0x44, 0x24, 0x20, 0xFE, 0xFF, 0xFF, 0xFF];
/// Delete 0x4F sent: `(unused, &handle)`. Build 25 hooks it (log only): ilhook moves its first 14 bytes (the stack
/// reserve, a rip-relative load ilhook relocates, and a load through `rdx`), all checked.
const SHARE_DELETE_SEND_OFFSET: usize = 0x1_40ca_1110 - 0x1_4000_0000;
const SHARE_DELETE_SEND_PROLOGUE: [u8; 14] = [0x48, 0x83, 0xEC, 0x28, 0x48, 0x8B, 0x0D, 0x45, 0x04, 0x0E, 0x03, 0x48, 0x8B, 0x02];
/// Create read: `(BuddyMan, packet)`; the packet's handle at +8, its owner at +0x10.
const SHARE_CREATE_READ_OFFSET: usize = 0x1_404b_7d80 - 0x1_4000_0000;
const SHARE_CREATE_READ_PROLOGUE: [u8; 20] =
    [0x4C, 0x8B, 0xDC, 0x53, 0x55, 0x56, 0x57, 0x41, 0x54, 0x41, 0x56, 0x41, 0x57, 0x48, 0x81, 0xEC, 0xC0, 0x00, 0x00, 0x00];
/// Delete read: `(BuddyMan, &handle)`; deletes only a spirit filed in BuddyMan+0x78.
const SHARE_DELETE_READ_OFFSET: usize = 0x1_404b_7080 - 0x1_4000_0000;
const SHARE_DELETE_READ_PROLOGUE: [u8; 16] = [0x48, 0x89, 0x5C, 0x24, 0x08, 0x57, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8B, 0xF9, 0x48, 0x8B, 0xDA];
/// The character at a handle: `ChrIns*(WorldChrMan, &handle)`.
const SHARE_FIND_OFFSET: usize = 0x1_4050_8cd0 - 0x1_4000_0000;
const SHARE_FIND_PROLOGUE: [u8; 12] = [0x48, 0x83, 0xEC, 0x28, 0xE8, 0x17, 0xFF, 0xFF, 0xFF, 0x48, 0x85, 0xC0];
/// The per-load WorldChrMan teardown (`rcx` = WorldChrMan).
const SHARE_TEARDOWN_OFFSET: usize = 0x1_4050_c560 - 0x1_4000_0000;
const SHARE_TEARDOWN_PROLOGUE: [u8; 16] = [0x48, 0x89, 0x5C, 0x24, 0x08, 0x48, 0x89, 0x6C, 0x24, 0x10, 0x48, 0x89, 0x74, 0x24, 0x18, 0x57];
/// Spec 2026-12-09/03 (PORT item 160; switch `spirit_create_any_block` reserved), probe only: the 0x4E reader's
/// per-element check (`rcx` = the parsed element; a bool in al). Its first chunk is 0x1F bytes: a push, the frame, the
/// -1 test, a register move and a local's store (21 bytes, no relative operand) before its first branch. The reader
/// (`0x140CA5800`, reached through the dispatcher's thunk) is its one caller.
const SHARE_BLOCK_CHECK_OFFSET: usize = 0x1_40ca_89a0 - 0x1_4000_0000;
const SHARE_BLOCK_CHECK_PROLOGUE: [u8; 21] =
    [0x40, 0x57, 0x48, 0x83, 0xEC, 0x40, 0x83, 0x79, 0x04, 0xFF, 0x48, 0x8B, 0xF9, 0xC7, 0x44, 0x24, 0x20, 0x00, 0x00, 0x00, 0x00];
const SHARE_READER_OFFSET: usize = 0x1_40ca_5800 - 0x1_4000_0000;
/// The reader's call of the check returns here (checked by the port script).
const SHARE_BLOCK_CHECK_RETURN_OFFSET: usize = 0x1_40ca_5977 - 0x1_4000_0000;
/// The trampoline type the check's body calls (hook.rs' RETN_ARITY row is tied to it).
pub(crate) type BlockCheckFn = extern "win64" fn(u64) -> u64;
/// The build 26 probe lines' own budget.
static LOGS26: AtomicU32 = AtomicU32::new(0);
const LOG26_MAX: u32 = 120;

const RECORD_LEN: usize = 0x48;
const RESEND_AFTER: Duration = Duration::from_secs(3);

static BASE: AtomicUsize = AtomicUsize::new(0);
static OK: AtomicU32 = AtomicU32::new(0);
static LOGS: AtomicU32 = AtomicU32::new(0);
const LOG_MAX: u32 = 400;
/// This game's own spirits' handles, noted every frame.
static OWN: Mutex<Vec<u64>> = Mutex::new(Vec::new());
/// This game's sent create records by handle.
static RECORDS: Mutex<Option<HashMap<u64, [u8; RECORD_LEN]>>> = Mutex::new(None);
static RESEND_AT: Mutex<Option<Instant>> = Mutex::new(None);

/// Progress kind 67 (build 25): "an entry your spirit's create needed is free here now: send your creates again". A
/// build 24 game logs it as an unknown kind and ignores it.
pub(crate) const KIND_SPIRIT_ROOM: u8 = 67;
/// Handles of dropped creates that wait for their entry to free here (at most [`WAITING_MAX`]).
static WAITING: Mutex<Vec<u64>> = Mutex::new(Vec::new());
const WAITING_MAX: usize = 32;
/// Copies created here, checked once 1 s later (handle, owner handle, when).
static CREATED: Mutex<Vec<(u64, u64, Instant)>> = Mutex::new(Vec::new());
const CREATED_CHECK: Duration = Duration::from_secs(1);
/// The member count of the last frame and when it last changed (the delete send's "a member joined or left" words).
static LAST_MEMBERS: AtomicUsize = AtomicUsize::new(0);
static MEMBERS_CHANGED: Mutex<Option<Instant>> = Mutex::new(None);
const MEMBER_CHANGE_WINDOW: Duration = Duration::from_secs(2);
/// When the member count last went down (a member left).
static MEMBER_LEFT: Mutex<Option<Instant>> = Mutex::new(None);
/// The build 25 lines' own budget (review of build 25: build 24's 400 lines stay for its own questions).
static LOGS25: AtomicU32 = AtomicU32::new(0);
const LOG25_MAX: u32 = 400;
/// Room words received: the folded handles whose create this game sends again.
static ROOM_ASKED: Mutex<Vec<u32>> = Mutex::new(Vec::new());
/// Spirit copies created here, watched for an owner that is gone (at most [`COPIES_MAX`]).
static COPIES: Mutex<Vec<Watched>> = Mutex::new(Vec::new());
const COPIES_MAX: usize = 32;
static GHOST_CHECKED: Mutex<Option<Instant>> = Mutex::new(None);
const GHOST_EVERY: Duration = Duration::from_millis(250);
const MODULES: usize = std::mem::offset_of!(ChrIns, modules);
const PHYSICS_MODULE: usize = std::mem::offset_of!(ChrInsModuleContainer, physics);
const PHYSICS_POSITION: usize = std::mem::offset_of!(CSChrPhysicsModule, position);

/// A spirit copy here and its owner's character (handle as filed in the copy).
#[derive(Clone, Copy)]
struct Watched {
    handle: u64,
    owner: u64,
    owner_seen: bool,
    last_seen: Instant,
    missing_since: Option<Instant>,
}

fn peek<T: Copy + Default>(addr: usize) -> T {
    if addr < 0x10000 {
        return T::default();
    }
    // SAFETY: callers pass fields of live game objects.
    unsafe { (addr as *const T).read_volatile() }
}

fn note(text: impl FnOnce() -> String) {
    if LOGS.fetch_add(1, Ordering::Relaxed) < LOG_MAX {
        log::info!("spirit_share: {}", text());
    }
}

fn note25(text: impl FnOnce() -> String) {
    if LOGS25.fetch_add(1, Ordering::Relaxed) < LOG25_MAX {
        log::info!("spirit_share: {}", text());
    }
}

fn note26(text: impl FnOnce() -> String) {
    if LOGS26.fetch_add(1, Ordering::Relaxed) < LOG26_MAX {
        log::info!("spirit_share: {}", text());
    }
}

fn at(offset: usize) -> usize {
    BASE.load(Ordering::Relaxed) + offset
}

fn on() -> bool {
    OK.load(Ordering::Relaxed) != 0 && live(Live::SpiritSharing) && live(Live::SpiritCleanup)
}

fn wcm() -> usize {
    peek::<usize>(at(SHARE_WCM_OFFSET))
}

/// A session with other members (a send with no session manager would read a null one).
fn members() -> usize {
    let sm = peek::<usize>(at(SHARE_SM_OFFSET));
    if sm < 0x10000 {
        return 0;
    }
    peek::<usize>(sm + 0x80).saturating_sub(peek::<usize>(sm + 0x78)) >> 8
}

fn find(handle: &u64) -> usize {
    let w = wcm();
    if w < 0x10000 {
        return 0;
    }
    // SAFETY: the byte-checked handle lookup with the live WorldChrMan and a pointer to a handle.
    let f: extern "win64" fn(usize, *const u64) -> usize = unsafe { std::mem::transmute(at(SHARE_FIND_OFFSET)) };
    f(w, handle)
}

pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    let checks: [(&str, usize, &[u8]); 6] = [
        ("create send", SHARE_CREATE_SEND_OFFSET, &SHARE_CREATE_SEND_PROLOGUE),
        ("delete send", SHARE_DELETE_SEND_OFFSET, &SHARE_DELETE_SEND_PROLOGUE),
        ("create read", SHARE_CREATE_READ_OFFSET, &SHARE_CREATE_READ_PROLOGUE),
        ("delete read", SHARE_DELETE_READ_OFFSET, &SHARE_DELETE_READ_PROLOGUE),
        ("handle lookup", SHARE_FIND_OFFSET, &SHARE_FIND_PROLOGUE),
        ("teardown", SHARE_TEARDOWN_OFFSET, &SHARE_TEARDOWN_PROLOGUE),
    ];
    for (name, off, bytes) in checks {
        if !crate::patch::code_matches(base + off, bytes) {
            log::warn!("spirit_share: the {name} at {:#x} does not read as expected; spirit clean-up is off", base + off);
            return;
        }
    }
    // SAFETY (all three): byte-checked entries whose stolen bytes hold no relative instruction (the delete send is
    // only called, never hooked); bodies run before the original on the game thread.
    unsafe {
        let a = crate::hook::place_jmp_back(
            "spirit_share: create send",
            base + SHARE_CREATE_SEND_OFFSET,
            |regs: *mut Registers| {
                let r = &*regs;
                let _ = catch_unwind(AssertUnwindSafe(|| create_sent(r)));
            },
            CallbackOption::None,
            HookFlags::empty(),
        );
        let b = crate::hook::place_retn("spirit_share: the spirit share create read", base + SHARE_CREATE_READ_OFFSET, create_read, CallbackOption::None, HookFlags::empty());
        let c = crate::hook::place_jmp_back(
            "spirit_share: teardown",
            base + SHARE_TEARDOWN_OFFSET,
            |_regs: *mut Registers| {
                let _ = catch_unwind(teardown);
            },
            CallbackOption::None,
            HookFlags::empty(),
        );
        match (a, b, c) {
            (Ok(a), Ok(b), Ok(c)) => {
                std::mem::forget(a);
                std::mem::forget(b);
                std::mem::forget(c);
                OK.store(1, Ordering::Relaxed);
                log::info!("spirit_share: create send, create read and the load teardown hooked");
                // Build 25 (log only): each own spirit removal's delete send, with its caller.
                let d = crate::hook::place_jmp_back(
                    "spirit_share: SHARE_DELETE_SEND_OFFSET",
                    base + SHARE_DELETE_SEND_OFFSET,
                    |regs: *mut Registers| {
                        let r = &*regs;
                        let _ = catch_unwind(AssertUnwindSafe(|| delete_sent(r)));
                    },
                    CallbackOption::None,
                    HookFlags::empty(),
                );
                match d {
                    Ok(d) => {
                        std::mem::forget(d);
                        log::info!("spirit_share: the delete send hooked (each own spirit removal is logged)");
                    }
                    Err(e) => log::warn!("spirit_share: hooking the delete send failed: {e:?}"),
                }
                install_block_probe(base);
            }
            (a, b, c) => log::warn!(
                "spirit_share: hooking failed (create send {:?}, create read {:?}, teardown {:?})",
                a.err(),
                b.err(),
                c.err()
            ),
        }
    }
}

/// Spec 2026-12-09/03 (PORT item 160): the stop rule reserved `spirit_create_any_block` (the element check already
/// accepts every block but -1 and the Colosseum's, so lifting it changes nothing outside the Colosseum); this probe
/// hook only logs what the check answers for each element (the game's own answer, unchanged).
fn install_block_probe(base: usize) {
    let site = base + SHARE_BLOCK_CHECK_OFFSET;
    if !crate::patch::code_matches(site, &SHARE_BLOCK_CHECK_PROLOGUE) {
        log::warn!("spirit_share: the 0x4E element check at {site:#x} does not read as expected; its probe is off");
        return;
    }
    // SAFETY: a byte-checked entry whose 21 stolen bytes hold no relative operand; the body forwards rcx (the check's one
    // argument) to the original and returns its answer unchanged.
    match unsafe { crate::hook::place_retn("spirit_share: the 0x4E element check (log)", site, block_check, CallbackOption::None, HookFlags::empty()) } {
        Ok(h) => {
            std::mem::forget(h);
            log::info!(
                "spirit_share: the 0x4E element check hooked at {site:#x} (log only; called by the reader {:#x}): spirit_create_any_block is reserved (PORT item 160)",
                base + SHARE_READER_OFFSET
            );
        }
        Err(e) => log::warn!("spirit_share: hooking the 0x4E element check failed: {e:?}"),
    }
}

/// The element check's body: the game's own answer, then one probe line (game thread: the WorldChrMan update).
fn block_check(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook's entry registers (read only), forwarded by value.
    let r = unsafe { &*regs };
    // SAFETY: the trampoline of the element check, one register argument, a bool in al.
    let f: BlockCheckFn = unsafe { std::mem::transmute(ori) };
    let answer = f(r.rcx);
    let _ = catch_unwind(AssertUnwindSafe(|| block_probe(r, answer as u8 != 0)));
    answer as usize
}

fn block_probe(r: &Registers, verdict: bool) {
    if !on() || !crate::door_watch::readable_always(r.rcx as usize, 0x18) {
        return;
    }
    let elem = r.rcx as usize;
    let block = peek::<i32>(elem + 4);
    let handle = peek::<u64>(elem + 8);
    let owner = peek::<u64>(elem + 0x10);
    let from_reader = r.rsp >= 0x10000 && peek::<usize>(r.rsp as usize) == at(SHARE_BLOCK_CHECK_RETURN_OFFSET);
    note26(|| {
        format!(
            "0x4E element read: handle {handle:#x} owner {owner:#x} block {block:#x}: the game's check {}{} (spirit_create_any_block reserved, PORT item 160)",
            spirits::create_block_words(block, verdict),
            if from_reader { "" } else { "; called from another place" }
        )
    });
}

/// A create 0x4E leaves this game: its record is kept for a later re-send.
fn create_sent(r: &Registers) {
    crate::solo_feel::spirit_log("create sent", r);
    let rec = r.rdx as usize;
    if !crate::door_watch::readable_always(rec, RECORD_LEN) {
        return;
    }
    let mut bytes = [0u8; RECORD_LEN];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = peek::<u8>(rec + i);
    }
    let handle = u64::from_le_bytes(bytes[8..16].try_into().unwrap_or_default());
    // Spec 2026-12-09/03 probe: the block the receivers' element check reads (+4).
    let block = i32::from_le_bytes(bytes[4..8].try_into().unwrap_or([0xFF; 4]));
    note26(|| {
        format!(
            "create sent for handle {handle:#x}: its block {block:#x} (the receivers' element check {})",
            if spirits::game_accepts_create_block(block) { "passes it" } else { "refuses it" }
        )
    });
    if let Ok(mut m) = RECORDS.lock() {
        m.get_or_insert_with(HashMap::new).insert(handle, bytes);
    }
}

/// A create 0x4E arrives: whatever this game holds at its handle is replaced, never filed twice.
fn create_read(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    crate::solo_feel::spirit_log("create read", r);
    let skip = catch_unwind(AssertUnwindSafe(|| guard_create(r.rcx as usize, r.rdx as usize))).unwrap_or(false);
    if skip {
        return 0;
    }
    // SAFETY: ilhook's trampoline of `create(BuddyMan, packet)`.
    let f: extern "win64" fn(u64, u64, u64, u64) -> u64 = unsafe { std::mem::transmute(ori) };
    f(r.rcx, r.rdx, r.r8, r.r9) as usize
}

/// Whether the create must be dropped (its handle names a character that is not a spirit copy).
fn guard_create(bm: usize, pkt: usize) -> bool {
    if !on() || bm < 0x10000 || !crate::door_watch::readable_always(pkt, 0x18) {
        return false;
    }
    let handle = peek::<u64>(pkt + 8);
    let chr = find(&handle);
    if chr == 0 {
        note_created(handle, peek::<u64>(pkt + 0x10));
        return false;
    }
    // Build 25 (live switch `spirit_slots`): only a copy of the same owner's spirit is deleted first.
    if live(Live::SpiritSlots) {
        let entry = entry_at(chr, handle, peek::<u64>(pkt + 0x10));
        if spirits::drop_create(entry) {
            let what = match entry {
                EntryKind::OwnSpirit => "this game's own spirit",
                EntryKind::MainPlayer => "this game's main player",
                EntryKind::OtherOwnerCopy => "another player's spirit copy",
                _ => "a character that is not a spirit copy",
            };
            let waits = spirits::waits_for_room(entry);
            if waits && let Ok(mut w) = WAITING.lock()
                && !w.contains(&handle)
                && w.len() < WAITING_MAX
            {
                w.push(handle);
            }
            let owner = peek::<u64>(pkt + 0x10);
            note25(|| {
                format!(
                    "create for handle {handle:#x} (owner {owner:#x}) dropped: the entry holds {what}{}",
                    if waits {
                        " (no room here: that spirit fights unseen here, on its owner's game; research 8 not done: whether \
                         its hits land on this game's enemies is unknown; room is asked for once the entry frees)"
                    } else {
                        ""
                    }
                )
            });
            return true;
        }
    }
    // SAFETY: the byte-checked delete read with the BuddyMan the create was given and a pointer to the handle.
    let delete: extern "win64" fn(usize, *const u64) = unsafe { std::mem::transmute(at(SHARE_DELETE_READ_OFFSET)) };
    delete(bm, &handle);
    if find(&handle) != 0 {
        note(|| format!("create for handle {handle:#x} dropped: that handle names another character here"));
        return true;
    }
    note(|| format!("create for handle {handle:#x}: the copy already here was replaced (a ghost or a re-send)"));
    note_created(handle, peek::<u64>(pkt + 0x10));
    false
}

/// What sits at a create's handle on this game (`chr` found there; `owner` = the packet's owner handle).
fn entry_at(chr: usize, handle: u64, owner: u64) -> EntryKind {
    let player = crate::patch::field::<usize>(wcm(), 0x1e508);
    let own = own_handles().contains(&handle);
    // ChrIns+0x1C9 bit 2 marks a spirit; +0x218 is its owner's handle.
    let spirit = peek::<u8>(chr + 0x1c9) & 4 != 0;
    let same_owner = owner != 0 && peek::<u64>(chr + 0x218) == owner;
    spirits::entry_kind(true, chr == player, own, spirit, same_owner)
}

fn note_created(handle: u64, owner: u64) {
    if !live(Live::SpiritSlots) {
        return;
    }
    if let Ok(mut c) = CREATED.lock()
        && c.len() < 16
    {
        c.push((handle, owner, Instant::now()));
    }
    if let Ok(mut c) = COPIES.lock() {
        c.retain(|w| w.handle != handle);
        if c.len() < COPIES_MAX {
            c.push(Watched { handle, owner, owner_seen: false, last_seen: Instant::now(), missing_since: None });
        }
    }
}

/// A character's physics position (each pointer checked: called once per copy, 1 s after its create).
fn chr_pos(chr: usize) -> Option<[f32; 3]> {
    if chr < 0x10000 || !crate::door_watch::readable_always(chr + MODULES, 8) {
        return None;
    }
    let slot = peek::<usize>(chr + MODULES) + PHYSICS_MODULE;
    if slot < 0x10000 || !crate::door_watch::readable_always(slot, 8) {
        return None;
    }
    let at = peek::<usize>(slot) + PHYSICS_POSITION;
    if at < 0x10000 + PHYSICS_POSITION || !crate::door_watch::readable_always(at, 12) {
        return None;
    }
    Some([peek::<f32>(at), peek::<f32>(at + 4), peek::<f32>(at + 8)])
}

/// A delete 0x4F leaves this game (an own spirit removed, or this module's teardown sends): its caller and whether a
/// member joined or left in the last 2 s (a "multiplayer dismisses spirits" gate would show here).
fn delete_sent(r: &Registers) {
    let ret = if r.rsp >= 0x10000 { peek::<usize>(r.rsp as usize) } else { 0 };
    let base = BASE.load(Ordering::Relaxed);
    // This module's own teardown send logs its own summary line (review of build 25: the shared budget).
    if !(ret > base && ret - base < 0x1000_0000) || !live(Live::SpiritSlots) {
        return;
    }
    let caller = format!("rva {:#x}", ret - base);
    let handle = peek::<u64>(r.rdx as usize);
    let recent = MEMBERS_CHANGED.lock().ok().and_then(|m| *m).is_some_and(|t| t.elapsed() <= MEMBER_CHANGE_WINDOW);
    note25(|| {
        format!(
            "own spirit {handle:#x} removed: delete sent from {caller}{}",
            if recent { " - a member joined or left in the last 2 s" } else { "" }
        )
    });
}

/// From flag_sync's receiver: another game says the entry one of our creates needed is free there now (`id` = that
/// create's handle folded). Only the game that sent that create sends it again, and only that one.
pub(crate) fn on_room(id: u32) {
    if id == 0 || !live(Live::SpiritSlots) {
        return;
    }
    if let Ok(mut r) = ROOM_ASKED.lock()
        && !r.contains(&id)
        && r.len() < WAITING_MAX
    {
        r.push(id);
    }
}

/// Dropped creates whose entry freed: one room word per handle.
fn room_check() {
    let freed: Vec<u64> = match WAITING.lock() {
        Ok(mut w) if !w.is_empty() => {
            let (gone, keep): (Vec<u64>, Vec<u64>) = w.iter().partition(|h| find(h) == 0);
            *w = keep;
            gone
        }
        _ => Vec::new(),
    };
    if freed.is_empty() || members() == 0 {
        return;
    }
    for h in &freed {
        crate::progress::report(KIND_SPIRIT_ROOM, spirits::fold(*h), crate::flag_sync::own_name());
    }
    note25(|| format!("spirit room sent for {} dropped create(s) {freed:#x?}: their entries are free here now", freed.len()));
}

/// The creates room words asked for: sent again when this game sent them and the spirit still lives.
fn room_resend() {
    let asked = ROOM_ASKED.lock().map(|mut r| std::mem::take(&mut *r)).unwrap_or_default();
    if asked.is_empty() || members() == 0 {
        return;
    }
    let records: Vec<(u64, [u8; RECORD_LEN])> = match RECORDS.lock() {
        Ok(m) => m
            .as_ref()
            .map(|m| m.iter().filter(|(h, _)| asked.contains(&spirits::fold(**h)) && find(h) != 0).map(|(h, b)| (*h, *b)).collect())
            .unwrap_or_default(),
        Err(_) => return,
    };
    if records.is_empty() {
        return;
    }
    // SAFETY: the byte-checked create send `(unused, &record)` with a record this game itself sent before.
    let send: extern "win64" fn(*const u64, *const u8) = unsafe { std::mem::transmute(at(SHARE_CREATE_SEND_OFFSET)) };
    let scratch = 0u64;
    for (_, rec) in &records {
        send(&scratch, rec.as_ptr());
    }
    let hs: Vec<u64> = records.iter().map(|(h, _)| *h).collect();
    note25(|| format!("spirit room: create re-sent for {hs:#x?} (a member has room for it now)"));
}

/// Copies whose owner's character was seen here and then stays gone: deleted (a guest that left sends no delete).
fn ghost_check(bm: usize) {
    if crate::join_speed::in_load() || bm < 0x10000 {
        return;
    }
    let due = GHOST_CHECKED.lock().is_ok_and(|mut g| {
        let due = g.is_none_or(|t| t.elapsed() >= GHOST_EVERY);
        if due {
            *g = Some(Instant::now());
        }
        due
    });
    if !due {
        return;
    }
    let left = MEMBER_LEFT.lock().ok().and_then(|m| *m);
    let mut ghosts = Vec::new();
    if let Ok(mut c) = COPIES.lock() {
        c.retain_mut(|w| {
            let chr = find(&w.handle);
            if chr == 0 {
                return false;
            }
            // The owner as filed in the copy (the packet's when unset).
            let filed = peek::<u64>(chr + 0x218);
            if filed != 0 {
                w.owner = filed;
            }
            if find(&w.owner) != 0 {
                w.owner_seen = true;
                w.last_seen = Instant::now();
                w.missing_since = None;
                return true;
            }
            let since = *w.missing_since.get_or_insert_with(Instant::now);
            let member_left = left.is_some_and(|l| l >= w.last_seen);
            if spirits::ghost_due(w.owner_seen, Some(since.elapsed()), member_left) {
                ghosts.push((w.handle, w.owner, since.elapsed(), member_left));
                return false;
            }
            true
        });
    }
    for (handle, owner, gone_for, member_left) in ghosts {
        // SAFETY: the byte-checked delete read with this game's BuddyMan and a pointer to the handle (the receive path
        // of a delete; it deletes only a spirit filed in BuddyMan+0x78).
        let delete: extern "win64" fn(usize, *const u64) = unsafe { std::mem::transmute(at(SHARE_DELETE_READ_OFFSET)) };
        delete(bm, &handle);
        let still = find(&handle) != 0;
        note25(|| {
            format!(
                "copy {handle:#x}: its owner {owner:#x} gone here for {:.1} s{} - {}",
                gone_for.as_secs_f32(),
                if member_left { " (a member left)" } else { "" },
                if still { "the delete left it here" } else { "deleted (no delete came from its owner)" }
            )
        });
    }
}

/// Copies created here, 1 s later: still there, their team and owner.
fn created_check() {
    let due: Vec<(u64, u64)> = match CREATED.lock() {
        Ok(mut c) => {
            let (due, keep): (Vec<_>, Vec<_>) = c.drain(..).partition(|(_, _, at)| at.elapsed() >= CREATED_CHECK);
            *c = keep;
            due.into_iter().map(|(h, o, _)| (h, o)).collect()
        }
        Err(_) => return,
    };
    for (handle, owner) in due {
        let chr = find(&handle);
        if chr == 0 {
            note25(|| format!("copy {handle:#x} (owner {owner:#x}) 1 s after its create: not here"));
            continue;
        }
        let (team, filed_owner) = (peek::<u8>(chr + 0x6c), peek::<u64>(chr + 0x218));
        // NpcParam at ChrIns+0x60 (solo_rules' look line reads it the same way).
        let npc = peek::<i32>(chr + 0x60);
        let owner_chr = find(&if filed_owner != 0 { filed_owner } else { owner });
        let apart = match (chr_pos(chr), chr_pos(owner_chr)) {
            (Some(a), Some(b)) => {
                let d = ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
                format!("{d:.1} m from its owner")
            }
            _ if owner_chr == 0 => "its owner does not resolve here".to_string(),
            _ => "distance unread".to_string(),
        };
        note25(|| {
            format!("copy {handle:#x} 1 s after its create: here, NpcParam {npc}, team {team}, owner {filed_owner:#x} (packet {owner:#x}), {apart}")
        });
    }
}

/// This game's own spirits now (empty out of a session or during a load).
pub(crate) fn own_now() -> Vec<u64> {
    if OK.load(Ordering::Relaxed) == 0 { Vec::new() } else { own_handles() }
}

/// This game's own spirits' handles: BuddyMan+0x78 is a map from owner key to a list of the owner's spirits.
fn own_handles() -> Vec<u64> {
    // The manager is briefly gone during a reload: field() checks it before adding the offset (test 1 crash).
    let w = wcm();
    let bm = crate::patch::field::<usize>(w, 0x1e538);
    let player = crate::patch::field::<usize>(w, 0x1e508);
    let head = crate::patch::field::<usize>(bm, 0x78);
    if w < 0x10000 || bm < 0x10000 || player < 0x10000 || head < 0x10000 {
        return Vec::new();
    }
    let key = peek::<i32>(peek::<usize>(player + 0x580) + 8);
    let mut best = head;
    let mut cur = peek::<usize>(head + 8);
    for _ in 0..64 {
        if cur < 0x10000 || peek::<u8>(cur + 0x19) != 0 {
            break;
        }
        if peek::<i32>(cur + 0x20) < key {
            cur = peek::<usize>(cur + 0x10);
        } else {
            best = cur;
            cur = peek::<usize>(cur);
        }
    }
    if best == head || peek::<i32>(best + 0x20) != key {
        return Vec::new();
    }
    let list = peek::<usize>(best + 0x30);
    let mut out = Vec::new();
    let mut node = peek::<usize>(list);
    for _ in 0..16 {
        if node < 0x10000 || node == list {
            break;
        }
        let chr = peek::<usize>(node + 0x10);
        if chr >= 0x10000 {
            out.push(peek::<u64>(chr + 8));
        }
        node = peek::<usize>(node);
    }
    out
}

/// The per-load teardown is about to free this game's spirits: the others are told to delete their copies.
fn teardown() {
    let handles = OWN.lock().map(|mut o| std::mem::take(&mut *o)).unwrap_or_default();
    if let Ok(mut m) = RECORDS.lock() {
        *m = None;
    }
    forget_waits(true);
    if handles.is_empty() || !on() || members() == 0 {
        return;
    }
    // SAFETY: the byte-checked delete send `(unused, &handle)`, a session manager with members checked above.
    let send: extern "win64" fn(*const u64, *const u64) = unsafe { std::mem::transmute(at(SHARE_DELETE_SEND_OFFSET)) };
    let scratch = 0u64;
    for h in &handles {
        send(&scratch, h);
    }
    note(|| format!("this game's load: delete sent for its {} spirit(s) {handles:#x?}", handles.len()));
}

/// The session's end: nothing waits for room any more. A load also frees every copy here (`copies` true); at the
/// session's end the copies stay watched, so a leaver's are deleted by [`ghost_check`].
fn forget_waits(copies: bool) {
    if let Ok(mut w) = WAITING.lock() {
        w.clear();
    }
    if let Ok(mut r) = ROOM_ASKED.lock() {
        r.clear();
    }
    if copies && let Ok(mut c) = COPIES.lock() {
        c.clear();
    }
}

/// From flag_sync's receiver: another member finished a load (show_players' notice).
pub fn member_loaded() {
    if let Ok(mut r) = RESEND_AT.lock() {
        *r = Some(Instant::now() + RESEND_AFTER);
    }
}

/// Every frame on the game thread.
pub fn tick() {
    let _ = catch_unwind(frame);
}

fn frame() {
    if !on() {
        return;
    }
    let now_members = members();
    let before_members = LAST_MEMBERS.swap(now_members, Ordering::Relaxed);
    if before_members != now_members
        && let Ok(mut m) = MEMBERS_CHANGED.lock()
    {
        *m = Some(Instant::now());
    }
    if now_members < before_members
        && let Ok(mut m) = MEMBER_LEFT.lock()
    {
        *m = Some(Instant::now());
    }
    if live(Live::SpiritSlots) {
        if now_members == 0 && before_members > 0 {
            // The session ended: no delete can be sent any more; the partners' build 25 games delete our copies when
            // our character stays gone there (ghost_check).
            let out = OWN.lock().map(|o| o.len()).unwrap_or(0);
            if out > 0 {
                note25(|| format!("the session ended with {out} own spirit(s) out: no delete sent (the others clean up their copies)"));
            }
            forget_waits(false);
        }
        room_check();
        room_resend();
        created_check();
        ghost_check(crate::patch::field::<usize>(wcm(), 0x1e538));
    }
    let handles = if members() > 0 { own_handles() } else { Vec::new() };
    if let Ok(mut o) = OWN.lock() {
        *o = handles;
    }
    let due = RESEND_AT.lock().is_ok_and(|mut r| match *r {
        Some(at) if Instant::now() >= at => {
            *r = None;
            true
        }
        _ => false,
    });
    if !due || members() == 0 {
        return;
    }
    let records: Vec<(u64, [u8; RECORD_LEN])> = match RECORDS.lock() {
        Ok(mut m) => {
            let map = m.get_or_insert_with(HashMap::new);
            map.retain(|h, _| find(h) != 0);
            map.iter().map(|(h, b)| (*h, *b)).collect()
        }
        Err(_) => return,
    };
    if records.is_empty() {
        return;
    }
    // SAFETY: the byte-checked create send `(unused, &record)` with a record this game itself sent before.
    let send: extern "win64" fn(*const u64, *const u8) = unsafe { std::mem::transmute(at(SHARE_CREATE_SEND_OFFSET)) };
    let scratch = 0u64;
    for (_, rec) in &records {
        send(&scratch, rec.as_ptr());
    }
    let hs: Vec<u64> = records.iter().map(|(h, _)| *h).collect();
    note(|| format!("a member finished a load: create re-sent for {} live spirit(s) {hs:#x?}", hs.len()));
}
