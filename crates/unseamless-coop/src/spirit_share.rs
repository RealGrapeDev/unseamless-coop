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

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use ilhook::x64::{CallbackOption, HookFlags, Registers, hook_closure_jmp_back, hook_closure_retn};

use crate::solo_rules::{Live, live};

const SHARE_WCM_OFFSET: usize = 0x1_43d6_d018 - 0x1_4000_0000;
const SHARE_SM_OFFSET: usize = 0x1_43d8_1560 - 0x1_4000_0000;
/// Create 0x4E sent: `(unused, &record)`.
const SHARE_CREATE_SEND_OFFSET: usize = 0x1_40ca_1030 - 0x1_4000_0000;
const SHARE_CREATE_SEND_PROLOGUE: [u8; 15] = [0x40, 0x57, 0x48, 0x83, 0xEC, 0x50, 0x48, 0xC7, 0x44, 0x24, 0x20, 0xFE, 0xFF, 0xFF, 0xFF];
/// Delete 0x4F sent: `(unused, &handle)`.
const SHARE_DELETE_SEND_OFFSET: usize = 0x1_40ca_1110 - 0x1_4000_0000;
const SHARE_DELETE_SEND_PROLOGUE: [u8; 11] = [0x48, 0x83, 0xEC, 0x28, 0x48, 0x8B, 0x0D, 0x45, 0x04, 0x0E, 0x03];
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
        let a = hook_closure_jmp_back(
            base + SHARE_CREATE_SEND_OFFSET,
            |regs: *mut Registers| {
                let r = &*regs;
                let _ = catch_unwind(AssertUnwindSafe(|| create_sent(r)));
            },
            CallbackOption::None,
            HookFlags::empty(),
        );
        let b = hook_closure_retn(base + SHARE_CREATE_READ_OFFSET, create_read, CallbackOption::None, HookFlags::empty());
        let c = hook_closure_jmp_back(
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
    if find(&handle) == 0 {
        return false;
    }
    // SAFETY: the byte-checked delete read with the BuddyMan the create was given and a pointer to the handle.
    let delete: extern "win64" fn(usize, *const u64) = unsafe { std::mem::transmute(at(SHARE_DELETE_READ_OFFSET)) };
    delete(bm, &handle);
    if find(&handle) != 0 {
        note(|| format!("create for handle {handle:#x} dropped: that handle names another character here"));
        return true;
    }
    note(|| format!("create for handle {handle:#x}: the copy already here was replaced (a ghost or a re-send)"));
    false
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
